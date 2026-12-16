// 截图：状态机、窗口生命周期、写剪贴板/文件
//
// 采集与编码在专用线程执行，不占用 Tauri 主线程。
// 图像只在内存中（base64），取消/关闭即释放，不落临时文件。

use crate::error::AppError;
use crate::models::ScreenshotPayload;
use crate::platform::focus::{self, ForegroundWindow, MonitorRect};
use crate::services::window::{HideReason, OverlayManager};
use base64::Engine;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, PhysicalPosition};

/// 截图窗口 label
pub const WINDOW_LABEL: &str = "screenshot";

/// 主浮层隐藏后等待一帧再采集，避免把退场中的浮层截进画面
const CAPTURE_DELAY: Duration = Duration::from_millis(80);

/// 等待前端解码完成的上限（窗口已加载）
const UI_READY_TIMEOUT: Duration = Duration::from_millis(500);

/// 首次创建窗口时 WebView 还要加载页面，等待上限放宽
const UI_READY_FIRST_TIMEOUT: Duration = Duration::from_millis(3000);

/// 单张 PNG 上限（base64 前）
const MAX_PNG_BYTES: usize = 32 * 1024 * 1024;

/// 一次截图的内存状态
struct ActiveShot {
    id: u64,
    png_base64: String,
    width: u32,
    height: u32,
    prev: Option<ForegroundWindow>,
}

#[derive(Default)]
struct Inner {
    current: Option<ActiveShot>,
    next_id: u64,
    ready: bool,
    /// 采集代次：取消时递增，让进行中的采集线程丢弃结果
    generation: u64,
}

/// 截图管理器
///
/// `active` 在采集前即置位，用于拦截截图期间的其他热键与浮层显示。
pub struct ScreenshotManager {
    inner: Mutex<Inner>,
    active: AtomicBool,
    modal: AtomicBool,
}

impl Default for ScreenshotManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenshotManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            active: AtomicBool::new(false),
            modal: AtomicBool::new(false),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// 保存对话框等模态窗口期间暂停失焦取消
    pub fn set_modal(&self, active: bool) {
        self.modal.store(active, Ordering::SeqCst);
    }

    pub fn is_modal(&self) -> bool {
        self.modal.load(Ordering::SeqCst)
    }

    /// 开始截图；重复触发直接忽略
    pub fn begin(app: &tauri::AppHandle) -> Result<(), AppError> {
        let manager = app.state::<ScreenshotManager>();
        if manager.active.swap(true, Ordering::SeqCst) {
            log::debug!("screenshot: already active, ignoring trigger");
            return Ok(());
        }

        // 采集代次：取消会让这次采集作废
        let generation = manager.generation();
        let result = manager.prepare(app, generation);
        if let Err(error) = result {
            manager.reset();
            log::error!("screenshot: prepare failed: {}", error);
            notify_failure(app, &error);
            return Err(error);
        }
        Ok(())
    }

    fn generation(&self) -> u64 {
        self.inner.lock().map(|inner| inner.generation).unwrap_or(0)
    }

    /// 取显示器、隐藏浮层、启动采集线程
    fn prepare(&self, app: &tauri::AppHandle, generation: u64) -> Result<(), AppError> {
        let monitor = focus::cursor_monitor_rect()?;

        // 恢复目标必须在隐藏浮层之前取：隐藏后 z-order 的下一个窗口不一定是用户原窗口
        let overlay = app.get_webview_window("overlay");
        let overlay_visible = overlay
            .as_ref()
            .and_then(|window| window.is_visible().ok())
            .unwrap_or(false);
        let prev = if overlay_visible {
            app.state::<OverlayManager>().prev_window()
        } else {
            focus::capture_foreground().filter(|window| window.pid != std::process::id())
        };

        if overlay_visible {
            if let Some(window) = overlay {
                if let Err(error) = app
                    .state::<OverlayManager>()
                    .hide(&window, HideReason::Screenshot)
                {
                    log::warn!("screenshot: hide overlay failed: {}", error);
                }
            }
        }

        let app_handle = app.clone();
        std::thread::Builder::new()
            .name("quick-screenshot".into())
            .spawn(move || {
                if let Err(error) = run_capture(&app_handle, generation, monitor, prev) {
                    log::error!("screenshot: capture failed: {}", error);
                    if let Some(manager) = app_handle.try_state::<ScreenshotManager>() {
                        manager.reset();
                    }
                    notify_failure(&app_handle, &error);
                }
            })
            .map_err(|error| {
                AppError::Internal(format!("failed to start screenshot worker: {}", error))
            })?;

        Ok(())
    }

    fn reset(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.current = None;
            inner.ready = false;
            inner.generation = inner.generation.wrapping_add(1);
        }
        self.active.store(false, Ordering::SeqCst);
        self.modal.store(false, Ordering::SeqCst);
    }

    /// 按 shot_id 取图像；shot_id 为 0 表示「当前这次」，过期 id 返回 None
    pub fn payload(&self, shot_id: u64) -> Option<ScreenshotPayload> {
        let inner = self.inner.lock().ok()?;
        let shot = inner.current.as_ref()?;
        if shot_id != 0 && shot.id != shot_id {
            return None;
        }
        Some(ScreenshotPayload {
            shot_id: shot.id,
            png_base64: shot.png_base64.clone(),
            width: shot.width,
            height: shot.height,
        })
    }

    /// 前端图像解码完成
    pub fn mark_ready(&self, shot_id: u64) {
        if let Ok(mut inner) = self.inner.lock() {
            if inner.current.as_ref().map(|shot| shot.id) == Some(shot_id) {
                inner.ready = true;
            }
        }
    }

    /// 当前截图是否仍是该 shot_id
    pub fn contains(&self, shot_id: u64) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.current.as_ref().map(|shot| shot.id) == Some(shot_id))
            .unwrap_or(false)
    }

    /// 结束一次截图：隐藏窗口、清空内存、恢复焦点
    pub fn finish(&self, app: &tauri::AppHandle, shot_id: u64) -> Result<(), AppError> {
        let prev = {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| AppError::Internal("screenshot state lock poisoned".into()))?;
            match inner.current.take() {
                Some(shot) if shot.id == shot_id => shot.prev,
                Some(shot) => {
                    // 过期请求：把当前截图放回去
                    inner.current = Some(shot);
                    log::debug!("screenshot: finish ignored for stale shot {}", shot_id);
                    return Ok(());
                }
                None => return Ok(()),
            }
        };

        if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
            if let Err(error) = window.hide() {
                log::warn!("screenshot: hide window failed: {}", error);
            }
        }

        self.active.store(false, Ordering::SeqCst);
        self.modal.store(false, Ordering::SeqCst);

        if let Some(prev) = prev {
            std::thread::spawn(move || {
                if let Err(error) = focus::restore(&prev, 150) {
                    log::warn!("screenshot: focus restoration failed: {}", error);
                }
            });
        }

        log::info!("screenshot: finished shot {}", shot_id);
        Ok(())
    }

    /// 关闭窗口（失焦 / CloseRequested）；只结束当前截图
    pub fn cancel(&self, app: &tauri::AppHandle) {
        let shot_id = self
            .inner
            .lock()
            .ok()
            .and_then(|inner| inner.current.as_ref().map(|shot| shot.id));
        match shot_id {
            Some(shot_id) => {
                if let Err(error) = self.finish(app, shot_id) {
                    log::warn!("screenshot: cancel failed: {}", error);
                }
            }
            // 采集还没结束就取消：作废代次，采集线程会丢弃结果
            None if self.is_active() => {
                log::info!("screenshot: cancelled during capture");
                self.reset();
            }
            None => {}
        }
    }

    /// 失焦后延迟确认，避免保存对话框 / 系统弹窗导致误取消
    pub fn on_blur(&self, app: &tauri::AppHandle) {
        if !self.is_active() || self.is_modal() {
            return;
        }
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let Some(manager) = app.try_state::<ScreenshotManager>() else {
                return;
            };
            if !manager.is_active() || manager.is_modal() {
                return;
            }
            let focused = app
                .get_webview_window(WINDOW_LABEL)
                .and_then(|window| window.is_focused().ok())
                .unwrap_or(false);
            if !focused {
                log::info!("screenshot: window lost focus, cancelling");
                manager.cancel(&app);
            }
        });
    }
}

/// 截图是否正在进行（供热键与浮层拦截）
pub fn is_active(app: &tauri::AppHandle) -> bool {
    app.try_state::<ScreenshotManager>()
        .map(|manager| manager.is_active())
        .unwrap_or(false)
}

/// 采集 → 编码 → 显示窗口
fn run_capture(
    app: &tauri::AppHandle,
    generation: u64,
    monitor: MonitorRect,
    prev: Option<ForegroundWindow>,
) -> Result<(), AppError> {
    std::thread::sleep(CAPTURE_DELAY);

    let image = crate::platform::screenshot::capture(&monitor)?;
    let png = crate::platform::imaging::rgba_to_png(image.width, image.height, &image.rgba)?;
    if png.len() > MAX_PNG_BYTES {
        log::warn!("screenshot: PNG too large: {} bytes", png.len());
        return Err(AppError::ScreenshotTooLarge);
    }
    let png_base64 = base64::engine::general_purpose::STANDARD.encode(&png);

    let manager = app
        .try_state::<ScreenshotManager>()
        .ok_or_else(|| AppError::Internal("screenshot manager unavailable".into()))?;

    let shot_id = {
        let mut inner = manager
            .inner
            .lock()
            .map_err(|_| AppError::Internal("screenshot state lock poisoned".into()))?;
        // 采集期间被取消：丢弃结果，也不再弹窗
        if inner.generation != generation {
            log::info!("screenshot: capture result discarded (cancelled)");
            return Ok(());
        }
        inner.next_id = inner.next_id.wrapping_add(1);
        inner.ready = false;
        inner.current = Some(ActiveShot {
            id: inner.next_id,
            png_base64,
            width: image.width,
            height: image.height,
            prev,
        });
        inner.next_id
    };

    let (window, created) = ensure_window(app)?;
    window.set_fullscreen_on_monitor(PhysicalPosition::new(monitor.x as f64, monitor.y as f64))?;

    // 事件只发给截图窗口；窗口首次创建可能错过，前端挂载后还会主动拉 payload
    let _ = app.emit_to(
        WINDOW_LABEL,
        "screenshot://armed",
        serde_json::json!({ "shot_id": shot_id }),
    );

    // 等前端把图解码出来再显示，避免闪一下白屏
    let timeout = if created {
        UI_READY_FIRST_TIMEOUT
    } else {
        UI_READY_TIMEOUT
    };
    let deadline = Instant::now() + timeout;
    let mut aborted = false;
    loop {
        let (ready, alive) = manager
            .inner
            .lock()
            .map(|inner| {
                (
                    inner.ready,
                    inner.current.as_ref().map(|shot| shot.id) == Some(shot_id),
                )
            })
            .unwrap_or((false, false));
        if !alive {
            aborted = true;
            break;
        }
        if ready || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    // 等待期间被取消：不再显示窗口
    if aborted {
        log::info!("screenshot: shot {} cancelled before showing", shot_id);
        return Ok(());
    }

    window.show()?;
    if let Err(error) = window.set_focus() {
        log::warn!("screenshot: set_focus failed: {}", error);
    }

    // X11 下 WM 可能延迟授予焦点，补一次
    #[cfg(target_os = "linux")]
    {
        std::thread::sleep(Duration::from_millis(50));
        if !window.is_focused().unwrap_or(false) {
            if let Err(error) = window.set_focus() {
                log::warn!("screenshot: retry set_focus failed: {}", error);
            }
        }
    }

    Ok(())
}

/// 创建或复用截图窗口；返回值第二项表示是否是本次新建
fn ensure_window(app: &tauri::AppHandle) -> Result<(tauri::WebviewWindow, bool), AppError> {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        return Ok((window, false));
    }

    let window = tauri::WebviewWindowBuilder::new(app, WINDOW_LABEL, tauri::WebviewUrl::default())
        .title("Quick 截图")
        .inner_size(640.0, 480.0)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .visible(false)
        .build()
        .map_err(|error| {
            log::error!("screenshot: create window failed: {}", error);
            AppError::Internal(format!("failed to create screenshot window: {}", error))
        })?;

    Ok((window, true))
}

fn notify_failure(app: &tauri::AppHandle, error: &AppError) {
    crate::services::notify::notify(app, "截图失败", &error.to_string());
}

/// base64 上限：32MB PNG 编码后约 44MB
const MAX_PNG_BASE64_BYTES: usize = 44 * 1024 * 1024;

/// 解码前端导出的 PNG base64
///
/// 兼容带 `data:image/png;base64,` 前缀的完整 Data URL。
pub fn decode_png_base64(input: &str) -> Result<Vec<u8>, AppError> {
    if input.len() > MAX_PNG_BASE64_BYTES {
        return Err(AppError::ScreenshotTooLarge);
    }
    let payload = match input.split_once(',') {
        Some((prefix, rest)) if prefix.starts_with("data:") => rest,
        _ => input,
    };
    base64::engine::general_purpose::STANDARD
        .decode(payload)
        .map_err(|error| {
            log::warn!("screenshot: invalid base64 payload: {}", error);
            AppError::ScreenshotCapture
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    #[allow(non_snake_case)]
    fn 解码纯base64() {
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"hello");
        assert_eq!(decode_png_base64(&encoded).expect("decode"), b"hello");
    }

    #[test]
    #[allow(non_snake_case)]
    fn 解码dataurl前缀() {
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"png");
        let data_url = format!("data:image/png;base64,{}", encoded);
        assert_eq!(decode_png_base64(&data_url).expect("decode"), b"png");
    }

    #[test]
    #[allow(non_snake_case)]
    fn 非法base64被拒绝() {
        assert!(decode_png_base64("!!!not-base64!!!").is_err());
    }
}
