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
use crate::services::window::{HideReason, OverlayManager, OverlayState};
use base64::Engine;
use state::{Event, Session, Step};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, PhysicalPosition};

/// 截图窗口 label
pub const WINDOW_LABEL: &str = "screenshot";

/// 采集前等一帧：让浮层/贴图的窗口操作与画面状态稳定（贴图由 hide_all 同步隐藏，
/// 但窗口消息仍在界面线程排队）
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
    /// 浮层是否留在本次冻结画面里：结束时把焦点交还浮层而不是 `prev`
    overlay_visible: bool,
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
    /// 浮层/详情是否被设成点击穿透：谁设谁清，失败兜底也能复位
    overlay_click_through: bool,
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

    /// 截图窗口显示前让浮层/详情让出鼠标：个别 WM 会把它们排在截图窗口之上，
    /// 透明留白区会吃掉画布上的点击
    fn set_click_through(&self, app: &tauri::AppHandle) {
        {
            let mut inner = self.lock();
            inner.overlay_click_through = true;
        }
        set_own_windows_click_through(app, true);
    }

    /// 结束/失败时复位点击穿透；只在真的设过时发消息，但每次都会清标记（幂等）
    fn clear_click_through(&self, app: &tauri::AppHandle) {
        let pending = {
            let mut inner = self.lock();
            std::mem::replace(&mut inner.overlay_click_through, false)
        };
        if pending {
            set_own_windows_click_through(app, false);
        }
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

    /// 取显示器、确定浮层是否参与冻结画面、启动采集线程
    fn prepare(&self, app: &tauri::AppHandle, generation: u64) -> Result<(), AppError> {
        let monitor = focus::cursor_monitor_rect()?;

        // 恢复目标必须在窗口状态变化之前取：浮层隐藏后 z-order 的下一个窗口不一定是用户原窗口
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

        // 浮层留在冻结画面里（截图结束后回到浮层）；不满足参与条件时退回旧行为先隐藏
        let overlay_panel = if overlay_visible {
            wait_overlay_settled(app);
            let state = app.state::<OverlayManager>().get_state();
            let panel = overlay
                .as_ref()
                .and_then(crate::services::window::panel_screen_rect)
                .filter(|rect| overlay_participates(state, Some(*rect), &monitor));
            if panel.is_none() {
                // 退场未结束 / 动画超时 / 浮层在别的显示器：立即隐藏且不恢复焦点，
                // 结束后由 prev 兜底（这类情况浮层本来就不在冻结画面里）
                log::info!("screenshot: overlay not in shot, hiding it");
                if let Some(window) = overlay.as_ref() {
                    if let Err(error) = app
                        .state::<OverlayManager>()
                        .hide(window, HideReason::Screenshot)
                    {
                        log::warn!("screenshot: hide overlay failed: {}", error);
                    }
                }
            }
            panel
        } else {
            None
        };

        // 贴图会盖在冻结画面上、也会被截进画面：采集前统一隐藏，结束后恢复
        app.state::<PinManager>().hide_all(app);

        let app_handle = app.clone();
        std::thread::Builder::new()
            .name("quick-screenshot".into())
            .spawn(move || {
                if let Err(error) =
                    run_capture(&app_handle, generation, monitor, prev, overlay_panel)
                {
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
        self.clear_click_through(app);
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
        let (steps, prev, resume_overlay) = {
            let mut inner = self.lock();
            let steps = state::advance(&mut inner.session, Event::Finish { shot_id });
            if steps.contains(&Step::Ignore) {
                log::debug!("screenshot: finish ignored for stale shot {}", shot_id);
                return Ok(());
            }
            let (prev, resume_overlay) = if steps.contains(&Step::ClearShot) {
                inner
                    .shot
                    .take()
                    .map(|shot| (shot.prev, shot.overlay_visible))
                    .unwrap_or((None, false))
            } else {
                (None, false)
            };
            (steps, prev, resume_overlay)
        };

        self.apply(app, &steps, prev, resume_overlay);
        log::info!("screenshot: finished shot {}", shot_id);
        Ok(())
    }

    /// 关闭窗口（失焦 / CloseRequested）；只结束当前截图
    pub fn cancel(&self, app: &tauri::AppHandle) {
        let (steps, prev, resume_overlay) = {
            let mut inner = self.lock();
            let steps = state::advance(&mut inner.session, Event::Cancel);
            if steps.contains(&Step::Ignore) {
                return;
            }
            if steps.contains(&Step::InvalidateCapture) {
                inner.generation = inner.generation.wrapping_add(1);
            }
            let (prev, resume_overlay) = if steps.contains(&Step::ClearShot) {
                inner
                    .shot
                    .take()
                    .map(|shot| (shot.prev, shot.overlay_visible))
                    .unwrap_or((None, false))
            } else {
                (None, false)
            };
            (steps, prev, resume_overlay)
        };

        self.apply(app, &steps, prev, resume_overlay);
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
                // 浮层还在冻结画面里时，个别 WM 可能把焦点留在浮层上：
                // 先把焦点抢回截图窗口，不要直接取消
                let overlay_focused = app
                    .get_webview_window("overlay")
                    .and_then(|window| window.is_focused().ok())
                    .unwrap_or(false);
                if overlay_focused {
                    log::info!("screenshot: overlay kept focus, reclaiming");
                    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
                        if let Err(error) = window.set_focus() {
                            log::warn!("screenshot: reclaim focus failed: {}", error);
                        }
                    }
                    return;
                }
                log::info!("screenshot: window lost focus, cancelling");
                manager.cancel(&app);
            }
        });
    }

    /// 执行状态机返回的动作
    fn apply(
        &self,
        app: &tauri::AppHandle,
        steps: &[Step],
        prev: Option<ForegroundWindow>,
        resume_overlay: bool,
    ) {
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

        // 浮层留在冻结画面里：把焦点交还浮层，面板状态（查询词 / 转换链）原样保留，
        // 不恢复 prev —— 那个目标由浮层关闭时再还原
        if resume_overlay {
            let app = app.clone();
            std::thread::spawn(move || {
                // 等界面线程处理完截图窗口的 hide，再复位穿透/焦点
                if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
                    let _ = window.is_visible();
                }
                if let Some(manager) = app.try_state::<ScreenshotManager>() {
                    manager.clear_click_through(&app);
                }
                // 保存对话框期间浮层/详情被降级过；保存成功后不会再走 set_modal(false)
                restore_own_windows_topmost(&app);
                let refocused = app
                    .get_webview_window("overlay")
                    .map(|overlay| {
                        app.state::<OverlayManager>()
                            .refocus_after_screenshot(&overlay)
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if refocused {
                    return;
                }
                // 浮层已经不在显示状态：退回原来的焦点恢复目标
                restore_focus(prev);
            });
            return;
        }

        // 浮层没有参与这次冻结画面：清掉可能的点击穿透，再按原逻辑恢复 prev
        self.clear_click_through(app);
        if steps.contains(&Step::RestoreFocus) {
            restore_focus(prev);
        }
    }
}

/// 尽力把焦点还给截图前的前台窗口
fn restore_focus(prev: Option<ForegroundWindow>) {
    let Some(prev) = prev else {
        return;
    };
    std::thread::spawn(move || {
        if let Err(error) = focus::restore(&prev, 150) {
            log::warn!("screenshot: focus restoration failed: {}", error);
        }
    });
}

/// 截图是否正在进行（供热键与浮层拦截）
pub fn is_active(app: &tauri::AppHandle) -> bool {
    app.try_state::<ScreenshotManager>()
        .map(|manager| manager.is_active())
        .unwrap_or(false)
}

/// 浮层入场/退场动画与在途焦点恢复的等待上限
const OVERLAY_SETTLE_TIMEOUT: Duration = Duration::from_millis(300);

/// 等浮层动画结束
///
/// `Showing` 采集到的是半透明面板；`Hiding` 之后还有一次焦点恢复（约 150ms），
/// 提前采集会被它抢前台。都只影响极短时序，超时后退化为「不参与」。
fn wait_overlay_settled(app: &tauri::AppHandle) {
    let manager = app.state::<OverlayManager>();
    let deadline = Instant::now() + OVERLAY_SETTLE_TIMEOUT;
    while matches!(
        manager.get_state(),
        OverlayState::Showing | OverlayState::Hiding
    ) {
        if Instant::now() >= deadline {
            log::warn!("screenshot: overlay animation not settled, degrading");
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// JSON 详情窗口的屏幕物理像素矩形（透明窗口，无阴影留白）
fn detail_screen_rect(app: &tauri::AppHandle) -> Option<ScreenRect> {
    let window = app.get_webview_window(crate::services::jsondetail::DETAIL_WINDOW_LABEL)?;
    if !window.is_visible().unwrap_or(false) {
        return None;
    }
    let position = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    Some(ScreenRect {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    })
}

/// 截图期间让浮层/详情点击穿透，结束后统一复位
///
/// 只处理可见窗口：隐藏的窗口会在 `show_inner` 里自己复位。
fn set_own_windows_click_through(app: &tauri::AppHandle, ignore: bool) {
    for label in ["overlay", crate::services::jsondetail::DETAIL_WINDOW_LABEL] {
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        if ignore && !window.is_visible().unwrap_or(false) {
            continue;
        }
        if let Err(error) = window.set_ignore_cursor_events(ignore) {
            log::warn!(
                "screenshot: {} click-through={} failed: {}",
                label,
                ignore,
                error
            );
        }
    }
}

/// 恢复浮层/详情的置顶状态（保存对话框期间被降级过）
fn restore_own_windows_topmost(app: &tauri::AppHandle) {
    for label in ["overlay", crate::services::jsondetail::DETAIL_WINDOW_LABEL] {
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        if let Err(error) = window.set_always_on_top(true) {
            log::warn!("screenshot: restore {} topmost failed: {}", label, error);
        }
    }
}

/// 浮层是否参与本次冻结画面
///
/// 只有稳定显示（`Shown`）且面板与采集显示器相交时才算：`Showing` 会截到半透明面板，
/// `Hiding` 之后还有一次焦点恢复；跨屏时浮层不在画面里，结束回焦会把焦点丢到另一块屏。
fn overlay_participates(
    state: OverlayState,
    panel: Option<ScreenRect>,
    monitor: &MonitorRect,
) -> bool {
    state == OverlayState::Shown
        && panel.is_some_and(|rect| !clip_windows_to_monitor(&[rect], monitor).is_empty())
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
    overlay_panel: Option<ScreenRect>,
) -> Result<(), AppError> {
    std::thread::sleep(CAPTURE_DELAY);

    let image = crate::platform::screenshot::capture(&monitor)?;

    // 与冻结画面同一时刻取窗口快照：截图窗口显示后画面不再变化，
    // 窗口列表与图像同源才能保证悬停高亮框和像素对齐。
    let hover = crate::platform::screenshot::hover_info();
    let mut windows = clip_windows_to_monitor(&hover.windows, &monitor);

    // 浮层保留在冻结画面里，但平台窗口枚举会过滤本进程窗口：
    // 把面板本体（以及旁边的 JSON 详情）补成最上层候选，悬停/单击才对得上画面。
    let overlay_in_shot = overlay_panel.is_some();
    if let Some(panel) = overlay_panel {
        let mut own = vec![panel];
        if let Some(detail) = detail_screen_rect(app) {
            own.push(detail);
        }
        windows.splice(0..0, clip_windows_to_monitor(&own, &monitor));
    }

    let cursor = hover.cursor.map(|point| ScreenPoint {
        x: point.x - monitor.x,
        y: point.y - monitor.y,
    });
    log::info!(
        "screenshot: hover targets: {} windows in monitor (overlay in shot: {})",
        windows.len(),
        overlay_in_shot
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
            overlay_visible: overlay_in_shot,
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

    // 窗口即将显示：让浮层/详情让出鼠标，避免透明留白吃掉画布上的点击。
    // 放在 show 之前而不是采集前：首次创建窗口要等 WebView 加载（最长 3s），
    // 那段时间浮层仍在用户眼前，直接穿透会显得"点不动"。
    if overlay_in_shot {
        manager.set_click_through(app);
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

    // 浮层还开着时，个别 WM 会把焦点留在浮层上：确认截图窗口真的拿到前台，
    // 否则键盘会进启动器输入框，Esc 还会把浮层关掉
    ensure_shot_focus(&window);

    Ok(())
}

/// 确认截图窗口拿到前台：失败时重试几次，仍失败只记日志（点击画布可自愈）
fn ensure_shot_focus(window: &tauri::WebviewWindow) {
    let deadline = Instant::now() + Duration::from_millis(300);
    let mut retries = 0;
    while !window.is_focused().unwrap_or(false) {
        if Instant::now() >= deadline {
            log::warn!("screenshot: shot window could not take focus");
            return;
        }
        if retries < 3 {
            retries += 1;
            if let Err(error) = window.set_focus() {
                log::warn!("screenshot: retry set_focus failed: {}", error);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 应用启动时预创建截图窗口
///
/// 截图窗口首次创建要等 WebView 加载与首帧合成；第一次截图会有一次可见的
/// 闪烁/延迟，后续复用窗口就正常。启动时先建好隐藏窗口，把这段初始化提前。
pub fn warm_up(app: &tauri::AppHandle) -> Result<(), AppError> {
    let (_window, created) = ensure_window(app)?;
    log::info!("screenshot: warm-up window ready (created={})", created);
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
        // 页面 body 是透明的（浮层需要），窗口底色固定黑色，
        // 避免首次显示时 WebView 首帧出现白底闪烁
        .background_color(tauri::utils::config::Color(0, 0, 0, 255))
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
    fn 浮层参与判定要求稳定显示且与显示器相交() {
        let monitor = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let panel = rect(640, 200, 640, 480);

        // 稳定显示且在采集显示器内：参与
        assert!(overlay_participates(
            OverlayState::Shown,
            Some(panel),
            &monitor
        ));
        // 动画中：不参与（半透明面板 + Hiding 之后还有焦点恢复）
        assert!(!overlay_participates(
            OverlayState::Showing,
            Some(panel),
            &monitor
        ));
        assert!(!overlay_participates(
            OverlayState::Hiding,
            Some(panel),
            &monitor
        ));
        assert!(!overlay_participates(
            OverlayState::Hidden,
            Some(panel),
            &monitor
        ));
        // 浮层在另一块显示器：不在冻结画面里，不参与
        assert!(!overlay_participates(
            OverlayState::Shown,
            Some(rect(2560, 200, 640, 480)),
            &monitor
        ));
        // 只露出不到 8px：视作不参与
        assert!(!overlay_participates(
            OverlayState::Shown,
            Some(rect(-636, 200, 640, 480)),
            &monitor
        ));
        // 拿不到矩形：不参与
        assert!(!overlay_participates(OverlayState::Shown, None, &monitor));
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
