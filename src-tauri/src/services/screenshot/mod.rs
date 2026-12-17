// 截图：状态机、窗口生命周期、写剪贴板/文件
//
// 采集与编码在专用线程执行，不占用 Tauri 主线程。
// 图像只在内存中（base64），取消/关闭即释放，不落临时文件。
// 生命周期分支集中在 `state`（纯函数 + 表驱动测试），这里只执行动作。

mod state;

use crate::error::AppError;
use crate::models::{ScreenPoint, ScreenRect, ScreenshotPayload};
use crate::platform::focus::{self, ForegroundWindow, MonitorRect};
use crate::services::pin::PinManager;
use crate::services::window::{HideReason, OverlayManager};
use base64::Engine;
use state::{Event, Session, Step};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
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

/// 悬停窗口裁剪后的最小可见尺寸（物理像素）：太小说明只露出边角，不值得高亮
const MIN_HOVER_WINDOW_SIZE: i32 = 8;

/// 一次截图的内存状态
struct ActiveShot {
    id: u64,
    png_base64: String,
    width: u32,
    height: u32,
    prev: Option<ForegroundWindow>,
    /// 采集自哪块显示器（贴图定位用）
    monitor: MonitorRect,
    /// 采集时刻的顶层窗口矩形（已裁剪到显示器，最上层在前）
    windows: Vec<ScreenRect>,
    /// 采集时刻光标位置（显示器内物理像素）
    cursor: Option<ScreenPoint>,
}

#[derive(Default)]
struct Inner {
    session: Session,
    shot: Option<ActiveShot>,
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

    /// 锁中毒后继续使用内部状态：截图是尽力而为的功能，宁可继续也不 panic
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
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

        // Wayland 在采集前就拒绝：否则会先连 X11，用户看到的是内部错误
        if crate::platform::screenshot::is_unsupported_session() {
            manager.reset(app);
            let error = AppError::ScreenshotUnsupported;
            log::warn!("screenshot: unsupported session");
            notify_failure(app, &error);
            return Err(error);
        }

        let generation = {
            let mut inner = manager.lock();
            let steps = state::advance(&mut inner.session, Event::Trigger);
            if steps.contains(&Step::StartCapture) {
                Some(inner.generation)
            } else {
                None
            }
        };

        let Some(generation) = generation else {
            log::warn!("screenshot: session not idle, ignoring trigger");
            manager.active.store(false, Ordering::SeqCst);
            return Ok(());
        };

        if let Err(error) = manager.prepare(app, generation) {
            manager.reset(app);
            log::error!("screenshot: prepare failed: {}", error);
            notify_failure(app, &error);
            return Err(error);
        }
        Ok(())
    }

    /// 取显示器、隐藏浮层、启动采集线程
    fn prepare(&self, app: &tauri::AppHandle, generation: u64) -> Result<(), AppError> {
        let monitor = focus::cursor_monitor_rect()?;

        // 恢复目标必须在隐藏浮层之前取：隐藏后 z-order 的下一个窗口不一定是用户原窗口
        let overlay = app.get_webview_window("overlay");
        let shot_window = app.get_webview_window(WINDOW_LABEL);
        let overlay_visible = overlay
            .as_ref()
            .and_then(|window| window.is_visible().ok())
            .unwrap_or(false);
        let prev = if overlay_visible {
            app.state::<OverlayManager>().prev_window()
        } else {
            // 排除本进程的浮层 / 截图窗口，但保留设置窗口作为恢复目标
            focus::capture_foreground().filter(|window| {
                !focus::is_transient_overlay(window, overlay.as_ref(), shot_window.as_ref())
            })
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

        // 贴图会盖在冻结画面上、也会被截进画面：采集前统一隐藏，结束后恢复
        app.state::<PinManager>().hide_all(app);

        let app_handle = app.clone();
        std::thread::Builder::new()
            .name("quick-screenshot".into())
            .spawn(move || {
                if let Err(error) = run_capture(&app_handle, generation, monitor, prev) {
                    log::error!("screenshot: capture failed: {}", error);
                    if let Some(manager) = app_handle.try_state::<ScreenshotManager>() {
                        manager.reset(&app_handle);
                    }
                    notify_failure(&app_handle, &error);
                }
            })
            .map_err(|error| {
                AppError::Internal(format!("failed to start screenshot worker: {}", error))
            })?;

        Ok(())
    }

    /// 失败兜底：回到空闲并作废进行中的采集
    fn reset(&self, app: &tauri::AppHandle) {
        {
            let mut inner = self.lock();
            inner.session = Session::default();
            inner.shot = None;
            inner.ready = false;
            inner.generation = inner.generation.wrapping_add(1);
        }
        self.active.store(false, Ordering::SeqCst);
        self.modal.store(false, Ordering::SeqCst);
        // 采集失败也要把截图期间隐藏的贴图放出来
        app.state::<PinManager>().show_all(app);
    }

    /// 按 shot_id 取图像；shot_id 为 0 表示「当前这次」，过期 id 返回 None
    pub fn payload(&self, shot_id: u64) -> Option<ScreenshotPayload> {
        let inner = self.lock();
        let shot = inner.shot.as_ref()?;
        if shot_id != 0 && shot.id != shot_id {
            return None;
        }
        Some(ScreenshotPayload {
            shot_id: shot.id,
            png_base64: shot.png_base64.clone(),
            width: shot.width,
            height: shot.height,
            windows: shot.windows.clone(),
            cursor: shot.cursor,
        })
    }

    /// 当前截图所在显示器矩形（贴图定位用）
    pub fn monitor_for(&self, shot_id: u64) -> Option<MonitorRect> {
        self.lock()
            .shot
            .as_ref()
            .filter(|shot| shot.id == shot_id)
            .map(|shot| shot.monitor)
    }

    /// 前端图像解码完成
    pub fn mark_ready(&self, shot_id: u64) {
        let mut inner = self.lock();
        if inner.shot.as_ref().map(|shot| shot.id) == Some(shot_id) {
            inner.ready = true;
        }
    }

    /// 当前截图是否仍是该 shot_id
    pub fn contains(&self, shot_id: u64) -> bool {
        self.lock()
            .shot
            .as_ref()
            .is_some_and(|shot| shot.id == shot_id)
    }

    /// 结束一次截图：隐藏窗口、清空内存、恢复焦点
    pub fn finish(&self, app: &tauri::AppHandle, shot_id: u64) -> Result<(), AppError> {
        let (steps, prev) = {
            let mut inner = self.lock();
            let steps = state::advance(&mut inner.session, Event::Finish { shot_id });
            if steps.contains(&Step::Ignore) {
                log::debug!("screenshot: finish ignored for stale shot {}", shot_id);
                return Ok(());
            }
            let prev = if steps.contains(&Step::ClearShot) {
                inner.shot.take().and_then(|shot| shot.prev)
            } else {
                None
            };
            (steps, prev)
        };

        self.apply(app, &steps, prev);
        log::info!("screenshot: finished shot {}", shot_id);
        Ok(())
    }

    /// 关闭窗口（失焦 / CloseRequested）；只结束当前截图
    pub fn cancel(&self, app: &tauri::AppHandle) {
        let (steps, prev) = {
            let mut inner = self.lock();
            let steps = state::advance(&mut inner.session, Event::Cancel);
            if steps.contains(&Step::Ignore) {
                return;
            }
            if steps.contains(&Step::InvalidateCapture) {
                inner.generation = inner.generation.wrapping_add(1);
            }
            let prev = if steps.contains(&Step::ClearShot) {
                inner.shot.take().and_then(|shot| shot.prev)
            } else {
                None
            };
            (steps, prev)
        };

        self.apply(app, &steps, prev);
        log::info!("screenshot: cancelled");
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

    /// 执行状态机返回的动作
    fn apply(&self, app: &tauri::AppHandle, steps: &[Step], prev: Option<ForegroundWindow>) {
        if steps.contains(&Step::HideWindow) {
            if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
                if let Err(error) = window.hide() {
                    log::warn!("screenshot: hide window failed: {}", error);
                }
            }
        }

        // 恢复贴图要在恢复焦点之前：贴图 show 可能会激活窗口
        app.state::<PinManager>().show_all(app);

        self.active.store(false, Ordering::SeqCst);
        self.modal.store(false, Ordering::SeqCst);

        if steps.contains(&Step::RestoreFocus) {
            if let Some(prev) = prev {
                std::thread::spawn(move || {
                    if let Err(error) = focus::restore(&prev, 150) {
                        log::warn!("screenshot: focus restoration failed: {}", error);
                    }
                });
            }
        }
    }
}

/// 截图是否正在进行（供热键与浮层拦截）
pub fn is_active(app: &tauri::AppHandle) -> bool {
    app.try_state::<ScreenshotManager>()
        .map(|manager| manager.is_active())
        .unwrap_or(false)
}

/// 屏幕绝对坐标的窗口矩形 → 显示器内相对坐标，丢弃只露出边角的窗口
///
/// 保留入参的 z-order（前端按顺序做命中测试，最上层在前）。
fn clip_windows_to_monitor(windows: &[ScreenRect], monitor: &MonitorRect) -> Vec<ScreenRect> {
    let monitor_right = monitor.x + monitor.width as i32;
    let monitor_bottom = monitor.y + monitor.height as i32;

    windows
        .iter()
        .filter_map(|rect| {
            let left = rect.x.max(monitor.x);
            let top = rect.y.max(monitor.y);
            let right = (rect.x + rect.width as i32).min(monitor_right);
            let bottom = (rect.y + rect.height as i32).min(monitor_bottom);
            let width = right - left;
            let height = bottom - top;
            if width < MIN_HOVER_WINDOW_SIZE || height < MIN_HOVER_WINDOW_SIZE {
                return None;
            }
            Some(ScreenRect {
                x: left - monitor.x,
                y: top - monitor.y,
                width: width as u32,
                height: height as u32,
            })
        })
        .collect()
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

    // 与冻结画面同一时刻取窗口快照：截图窗口显示后画面不再变化，
    // 窗口列表与图像同源才能保证悬停高亮框和像素对齐。
    let hover = crate::platform::screenshot::hover_info();
    let windows = clip_windows_to_monitor(&hover.windows, &monitor);
    let cursor = hover.cursor.map(|point| ScreenPoint {
        x: point.x - monitor.x,
        y: point.y - monitor.y,
    });
    log::info!(
        "screenshot: hover targets: {} windows in monitor",
        windows.len()
    );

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
        let mut inner = manager.lock();
        // 采集期间被取消：丢弃结果，也不再弹窗
        if inner.generation != generation {
            log::info!("screenshot: capture result discarded (cancelled)");
            return Ok(());
        }
        inner.next_id = inner.next_id.wrapping_add(1);
        let id = inner.next_id;
        inner.ready = false;
        inner.shot = Some(ActiveShot {
            id,
            png_base64,
            width: image.width,
            height: image.height,
            prev,
            monitor,
            windows,
            cursor,
        });
        let steps = state::advance(&mut inner.session, Event::Captured { shot_id: id });
        debug_assert!(steps.contains(&Step::AwaitFirstFrame));
        id
    };

    let (window, created) = ensure_window(app)?;
    // 保存对话框期间会临时取消置顶，每次截图都恢复，避免窗口被别的应用压住
    if let Err(error) = window.set_always_on_top(true) {
        log::warn!("screenshot: restore topmost failed: {}", error);
    }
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
        let (ready, alive) = {
            let inner = manager.lock();
            (
                inner.ready,
                inner.shot.as_ref().map(|shot| shot.id) == Some(shot_id),
            )
        };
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

    // 先进入 Selecting：show 之后到设焦点之间可能收到失焦事件，
    // 若仍停在 Capturing，取消会走「窗口未显示」分支而不隐藏窗口。
    {
        let mut inner = manager.lock();
        if inner.shot.as_ref().map(|shot| shot.id) == Some(shot_id) {
            state::advance(&mut inner.session, Event::Revealed);
        }
    }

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

    fn rect(x: i32, y: i32, width: u32, height: u32) -> ScreenRect {
        ScreenRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn 裁剪窗口到显示器并转相对坐标() {
        let monitor = MonitorRect {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
        };
        let clipped = clip_windows_to_monitor(
            &[
                rect(1900, 100, 200, 200),
                rect(2000, 200, 800, 600),
                rect(4000, 300, 800, 400),
            ],
            &monitor,
        );

        assert_eq!(
            clipped,
            vec![
                rect(0, 100, 180, 200),
                rect(80, 200, 800, 600),
                rect(2080, 300, 480, 400),
            ]
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 显示器外的窗口被丢弃() {
        let monitor = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert!(clip_windows_to_monitor(&[rect(-500, -500, 400, 400)], &monitor).is_empty());
        assert!(clip_windows_to_monitor(&[rect(2000, 100, 400, 400)], &monitor).is_empty());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 裁剪后过小的窗口被丢弃() {
        let monitor = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert!(clip_windows_to_monitor(&[rect(1915, 100, 100, 100)], &monitor).is_empty());
        assert!(clip_windows_to_monitor(&[rect(0, 0, 1920, 4)], &monitor).is_empty());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 裁剪保留最上层顺序() {
        let monitor = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let clipped = clip_windows_to_monitor(
            &[rect(100, 100, 200, 200), rect(0, 0, 1920, 1080)],
            &monitor,
        );
        assert_eq!(clipped[0], rect(100, 100, 200, 200));
        assert_eq!(clipped[1], rect(0, 0, 1920, 1080));
    }
}
