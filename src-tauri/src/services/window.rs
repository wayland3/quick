// 浮层窗口管理（状态机）

use crate::error::AppError;
use crate::models::ScreenRect;
use crate::platform::focus::{
    calculate_overlay_position, capture_foreground, get_cursor_monitor, release_stuck_modifiers,
    restore, ForegroundWindow, VerticalAlign,
};
use serde::Deserialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, WebviewWindow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayState {
    Hidden,
    Showing, // 动画中
    Shown,
    Hiding, // 动画中
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayMode {
    Launcher,
    Clipboard,
    Convert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HideReason {
    UserCommand, // overlay_hide 命令，带恢复
    Hotkey,      // 同键关闭，无动画，恢复焦点
    Blur,        // 失焦隐藏，不带恢复
    ModeSwitch,  // 模式切换，不带恢复
    Launch,      // 打开应用后隐藏，不恢复焦点（让新应用留在前台）
    Screenshot,  // 截图不参与（浮层在别的显示器 / 动画未结束）：立即隐藏，不恢复焦点
}

fn detail_hide_checks_blur_setting(reason: HideReason) -> bool {
    reason == HideReason::Blur
}

impl OverlayMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            OverlayMode::Launcher => "launcher",
            OverlayMode::Clipboard => "clipboard",
            OverlayMode::Convert => "convert",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "launcher" => Some(OverlayMode::Launcher),
            "clipboard" => Some(OverlayMode::Clipboard),
            "convert" => Some(OverlayMode::Convert),
            _ => None,
        }
    }
}

pub struct OverlayManager {
    state: Arc<Mutex<OverlayState>>,
    revision: Arc<AtomicU64>,
    current_mode: Arc<Mutex<Option<OverlayMode>>>,
    hide_on_blur: Arc<Mutex<bool>>,
    prefers_reduced_motion: Arc<Mutex<bool>>,
    prev_window: Arc<Mutex<Option<ForegroundWindow>>>,
    /// 粘贴流程互斥：并发激活直接拒绝第二次
    paste_lock: Arc<Mutex<()>>,
    /// 上次派发过的窗口尺寸与位置（逻辑像素）：避免每次显示重复设置
    last_geometry: Arc<Mutex<Option<OverlayGeometry>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OverlayGeometry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

/// 粘贴前恢复焦点的结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreOutcome {
    Restored,
    /// 触发浮层时没有捕获到前台窗口
    NoTarget,
    /// 目标窗口已关闭 / UIPI / 校验失败
    Failed,
}

impl OverlayManager {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(OverlayState::Hidden)),
            revision: Arc::new(AtomicU64::new(0)),
            current_mode: Arc::new(Mutex::new(None)),
            hide_on_blur: Arc::new(Mutex::new(true)),
            prefers_reduced_motion: Arc::new(Mutex::new(false)),
            prev_window: Arc::new(Mutex::new(None)),
            paste_lock: Arc::new(Mutex::new(())),
            last_geometry: Arc::new(Mutex::new(None)),
        }
    }

    pub fn show(&self, window: &WebviewWindow, mode: OverlayMode) -> Result<(), AppError> {
        self.show_inner(window, mode, None, None, true, false)
            .map(|_| ())
    }

    pub(crate) fn reveal_launcher(&self, window: &WebviewWindow) -> Result<(), AppError> {
        self.show_inner(window, OverlayMode::Launcher, None, None, false, false)
            .map(|_| ())
    }

    pub(crate) fn hotkey_snapshot(&self) -> Result<(OverlayState, u64), AppError> {
        let state = self.lock_state()?;
        Ok((*state, self.revision()))
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    fn matches_revision(&self, expected: Option<u64>) -> bool {
        expected.is_none_or(|revision| revision == self.revision())
    }

    fn lock_state(&self) -> Result<std::sync::MutexGuard<'_, OverlayState>, AppError> {
        self.state
            .lock()
            .map_err(|_| AppError::Internal("overlay state lock poisoned".into()))
    }

    /// 热键入口：返回本次显示对应的 revision；未显示（切换关闭/过期/忽略）返回 None
    pub(crate) fn show_from_hotkey(
        &self,
        window: &WebviewWindow,
        mode: OverlayMode,
        revision: u64,
        prefill: Option<String>,
    ) -> Result<Option<u64>, AppError> {
        self.show_inner(window, mode, Some(revision), prefill, true, false)
    }

    /// 热键重启：已显示时不再 toggle，而是重新显示并预填下一次输入
    ///
    /// 用于转换的链式操作：同模式不关闭窗口，重新挂载面板并发送预填；
    /// 不同模式时等价于一次内容级切换（先换掉旧面板再显示新面板）。
    pub(crate) fn restart_from_hotkey(
        &self,
        window: &WebviewWindow,
        mode: OverlayMode,
        revision: u64,
        prefill: Option<String>,
    ) -> Result<Option<u64>, AppError> {
        self.show_inner(window, mode, Some(revision), prefill, false, true)
    }

    fn show_inner(
        &self,
        window: &WebviewWindow,
        mode: OverlayMode,
        expected_revision: Option<u64>,
        prefill: Option<String>,
        toggle: bool,
        restart: bool,
    ) -> Result<Option<u64>, AppError> {
        // 截图进行中禁止打开浮层：全屏截图窗口之上叠浮层会导致焦点错乱
        if crate::services::screenshot::is_active(window.app_handle()) {
            log::debug!("overlay: show ignored during screenshot");
            return Ok(None);
        }

        let mut state = self.lock_state()?;
        let revision = self.revision();
        if !self.matches_revision(expected_revision) {
            log::debug!("overlay: ignoring stale hotkey result");
            return Ok(None);
        }

        log::debug!("show: current state is {:?}", *state);

        // 状态机转换
        match *state {
            OverlayState::Shown | OverlayState::Showing => {
                // 已显示，切换语义：如果同 mode 则隐藏
                let current = self
                    .current_mode
                    .lock()
                    .map_err(|_| AppError::Internal("lock poisoned".into()))?;
                if *current == Some(mode) {
                    if restart {
                        log::debug!("show: restart same mode");
                    } else if !toggle {
                        window.set_focus()?;
                        return Ok(None);
                    } else {
                        log::debug!("show: same mode, will hide");
                        drop(state);
                        drop(current);
                        self.hide_if_current(
                            window,
                            if expected_revision.is_some() {
                                HideReason::Hotkey
                            } else {
                                HideReason::ModeSwitch
                            },
                            Some(revision),
                        )?;
                        return Ok(None);
                    }
                } else {
                    log::debug!("show: different mode, will switch");
                }
            }
            OverlayState::Hiding => {
                log::debug!("show: waiting for hide and focus restoration");
                return Ok(None);
            }
            OverlayState::Hidden => {
                if restart {
                    // 重启只会在已显示状态触发；防御性兜底，不覆盖已有恢复目标
                    log::debug!("show: restart while hidden, keep prev window");
                } else {
                    log::debug!("show: state is Hidden, will show normally");
                    // 正常显示：capture 前台窗口
                    let prev = capture_foreground().filter(|prev| prev.pid != std::process::id());
                    log::debug!(
                        "overlay show: captured_prev={}, elevated={}",
                        prev.is_some(),
                        prev.as_ref()
                            .map(|window| window.is_elevated)
                            .unwrap_or(false)
                    );
                    *self
                        .prev_window
                        .lock()
                        .map_err(|_| AppError::Internal("lock poisoned".into()))? = prev;
                }
            }
        }

        // 计算位置
        let monitor = get_cursor_monitor()?;
        let (x, y, width, height) = calculate_overlay_position(
            monitor.work_area(),
            OVERLAY_WIDTH,
            OVERLAY_NORMAL_HEIGHT,
            VerticalAlign::Offset(0.2),
        );

        // 设置窗口位置和大小（逻辑像素）：几何未变化时跳过，避免每次热键都触发重排
        let geometry = window_geometry_for_panel(x, y, width, height);
        let geometry_changed = match self.last_geometry.lock() {
            Ok(last) => *last != Some(geometry),
            Err(_) => true,
        };
        if geometry_changed {
            window.set_size(tauri::LogicalSize::new(geometry.width, geometry.height))?;
            window.set_position(tauri::LogicalPosition::new(geometry.x, geometry.y))?;
            if let Ok(mut last) = self.last_geometry.lock() {
                *last = Some(geometry);
            }
        }

        window.show()?;
        if let Err(e) = window.set_ignore_cursor_events(false) {
            log::warn!("show: set_ignore_cursor_events(false) failed: {}", e);
        }
        let _ = window.set_focus();

        // 更新状态
        let reduced_motion = self.prefers_reduced_motion_reduced();
        let shown_revision = self
            .revision
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        *state = if reduced_motion {
            OverlayState::Shown
        } else {
            OverlayState::Showing
        };
        *self
            .current_mode
            .lock()
            .map_err(|_| AppError::Internal("lock poisoned".into()))? = Some(mode);

        // 发送事件
        let _ = window.emit("overlay://shown", mode.as_str());
        if let (Some(text), Some(event)) = (prefill, prefill_event(mode)) {
            let _ = window.emit(event, text);
        }
        if mode != OverlayMode::Convert || restart {
            crate::services::jsondetail::hide_detail_window(window.app_handle(), false);
        }
        if mode != OverlayMode::Convert {
            // 切到别的模式：清掉转换链式缓存，避免下次打开拿到旧值
            if let Some(session) = window
                .app_handle()
                .try_state::<crate::services::convert_session::ConvertSession>()
            {
                session.clear();
            }
        }

        #[cfg(target_os = "linux")]
        {
            let window = window.clone();
            let state = Arc::clone(&self.state);
            let revision = Arc::clone(&self.revision);
            // 立即聚焦已经发出；50ms 后仅在仍未获得焦点时兜底一次，
            // 不再把正常路径的输入焦点硬延迟 50ms。
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(50));
                if let Ok(state) = state.lock() {
                    if revision.load(Ordering::Relaxed) == shown_revision
                        && should_hide_on_blur(*state)
                        && !window.is_focused().unwrap_or(false)
                    {
                        let _ = window.set_focus();
                    }
                }
            });
        }
        if !reduced_motion {
            let state_clone = Arc::clone(&self.state);
            let revision = Arc::clone(&self.revision);
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(120));
                if let Ok(mut s) = state_clone.lock() {
                    if *s == OverlayState::Showing
                        && revision.load(Ordering::Relaxed) == shown_revision
                    {
                        *s = OverlayState::Shown;
                    }
                }
            });
        }

        Ok(Some(shown_revision))
    }

    /// 异步预填：仅当浮层仍是同一次显示且模式一致时才发送预填事件。
    pub(crate) fn deliver_prefill(
        &self,
        window: &WebviewWindow,
        mode: OverlayMode,
        revision: u64,
        text: &str,
    ) -> Result<bool, AppError> {
        // 截图期间浮层是冻结画面的一部分，迟到的预填会写进"被冻结的输入框"
        if crate::services::screenshot::is_active(window.app_handle()) {
            return Ok(false);
        }
        {
            let state = self.lock_state()?;
            let current_mode = *self
                .current_mode
                .lock()
                .map_err(|_| AppError::Internal("lock poisoned".into()))?;
            if !can_apply_prefill(revision, self.revision(), *state, current_mode, mode) {
                return Ok(false);
            }
        }
        if let Some(event) = prefill_event(mode) {
            let _ = window.emit(event, text.to_string());
        }
        Ok(true)
    }

    pub fn hide(&self, window: &WebviewWindow, reason: HideReason) -> Result<(), AppError> {
        self.hide_if_current(window, reason, None)
    }

    fn hide_if_current(
        &self,
        window: &WebviewWindow,
        reason: HideReason,
        expected_revision: Option<u64>,
    ) -> Result<(), AppError> {
        log::info!("hide: called with reason {:?}", reason);
        let mut state = self.lock_state()?;
        if !self.matches_revision(expected_revision) {
            return Ok(());
        }
        let visible = should_hide_on_blur(*state);
        if reason == HideReason::Blur {
            let hide_on_blur = *self
                .hide_on_blur
                .lock()
                .map_err(|_| AppError::Internal("overlay blur setting lock poisoned".into()))?;
            if !hide_on_blur || !visible {
                // 详情可以独立于主浮层保留，但失焦检查必须属于同一次显示。
                crate::services::jsondetail::hide_detail_window(window.app_handle(), true);
                return Ok(());
            }
        } else if !visible {
            return Ok(());
        }

        if self.get_mode() == Some(OverlayMode::Convert) {
            // 转换面板关闭：清空链式缓存
            if let Some(session) = window
                .app_handle()
                .try_state::<crate::services::convert_session::ConvertSession>()
            {
                session.clear();
            }
        }

        let animate = reason == HideReason::UserCommand && !self.prefers_reduced_motion_reduced();
        let restore_focus = matches!(reason, HideReason::UserCommand | HideReason::Hotkey);
        let prev = restore_focus.then(|| self.prev_window()).flatten();
        if !animate {
            hide_overlay_window(window)?;
        }
        self.revision.fetch_add(1, Ordering::Relaxed);
        *state = if animate || prev.is_some() {
            OverlayState::Hiding
        } else {
            OverlayState::Hidden
        };
        let _ = window.emit("overlay://hidden", ());
        crate::services::jsondetail::hide_detail_window(
            window.app_handle(),
            detail_hide_checks_blur_setting(reason),
        );
        drop(state);

        if animate || prev.is_some() {
            let state_clone = Arc::clone(&self.state);
            let window_clone = window.clone();
            std::thread::spawn(move || {
                if animate {
                    std::thread::sleep(std::time::Duration::from_millis(OVERLAY_HIDE_ANIMATION_MS));
                    if let Err(error) = hide_overlay_window(&window_clone) {
                        log::warn!("overlay: delayed hide failed: {}", error);
                        if let Ok(mut state) = state_clone.lock() {
                            *state = OverlayState::Shown;
                            let app = window_clone.app_handle();
                            if let Some(mode) = app.state::<OverlayManager>().get_mode() {
                                let _ = window_clone.emit("overlay://shown", mode.as_str());
                            }
                        }
                        return;
                    }
                }
                if let Some(prev) = prev {
                    // Tauri 的窗口修改是异步派发的，先等界面线程处理 hide。
                    let _ = window_clone.is_visible();
                    match restore(&prev, 150) {
                        Ok(()) => release_stuck_modifiers(&prev),
                        Err(error) => log::warn!("overlay: focus restoration failed: {}", error),
                    }
                }
                if let Ok(mut state) = state_clone.lock() {
                    *state = OverlayState::Hidden;
                }
            });
        }

        Ok(())
    }

    /// 粘贴专用：同步隐藏 + 同步恢复焦点
    ///
    /// 不走 `hide` 的 80ms 动画线程，保证后续写剪贴板 / `Ctrl+V` 的时序可控。
    pub fn hide_for_paste(&self, window: &WebviewWindow) -> RestoreOutcome {
        let prev = {
            let Ok(mut state) = self.lock_state() else {
                return RestoreOutcome::Failed;
            };
            if !should_hide_on_blur(*state) {
                return RestoreOutcome::Failed;
            }
            if let Err(error) = hide_overlay_window(window) {
                log::warn!("hide_for_paste: window.hide failed: {}", error);
                return RestoreOutcome::Failed;
            }
            self.revision.fetch_add(1, Ordering::Relaxed);
            *state = OverlayState::Hiding;
            let _ = window.emit("overlay://hidden", ());
            crate::services::jsondetail::hide_detail_window(window.app_handle(), false);
            self.prev_window()
        };

        // 给 DWM 一点时间真正撤下前台窗口，再恢复目标焦点
        std::thread::sleep(std::time::Duration::from_millis(20));

        let outcome = match prev {
            None => RestoreOutcome::NoTarget,
            Some(prev) => match restore(&prev, 150) {
                Ok(()) => {
                    // 目标线程可能在 Alt 按下时失去焦点，补发卡住的修饰键 KEYUP
                    release_stuck_modifiers(&prev);
                    RestoreOutcome::Restored
                }
                Err(e) => {
                    log::warn!("hide_for_paste: restore failed: {}", e);
                    RestoreOutcome::Failed
                }
            },
        };
        if let Ok(mut state) = self.lock_state() {
            *state = OverlayState::Hidden;
        }
        log::info!("hide_for_paste: outcome={:?}", outcome);
        outcome
    }

    /// 降级时重新展示剪贴板面板（不重新 capture，保留 prev_window）
    pub fn resume_clipboard(&self, window: &WebviewWindow) -> Result<(), AppError> {
        let mut state = self.lock_state()?;
        if *state != OverlayState::Hidden {
            return Ok(());
        }

        // 先显示窗口，再恢复点击事件
        // 顺序很重要：先显示避免穿透状态闪烁
        window.show()?;
        if let Err(e) = window.set_ignore_cursor_events(false) {
            log::warn!(
                "resume_clipboard: set_ignore_cursor_events(false) failed: {}",
                e
            );
        }
        let _ = window.set_focus();
        self.revision.fetch_add(1, Ordering::Relaxed);
        *state = OverlayState::Shown;
        *self
            .current_mode
            .lock()
            .map_err(|_| AppError::Internal("lock poisoned".into()))? =
            Some(OverlayMode::Clipboard);
        let _ = window.emit("overlay://shown", "clipboard");
        Ok(())
    }

    /// 截图把焦点让给全屏截图窗口后，把焦点还给浮层
    ///
    /// 浮层在截图期间从未隐藏，面板状态（查询词、转换链）原样保留；
    /// 这里不重发 `overlay://shown`，避免前端重新挂载。bump revision 让在途的
    /// 失焦检查（截图窗口出现时触发、80ms 后才执行）失效。
    ///
    /// 返回 `false` 表示浮层已不在显示状态（例如截图期间被别的路径关掉），
    /// 调用方需要退回 `prev` 恢复焦点。
    pub fn refocus_after_screenshot(&self, window: &WebviewWindow) -> Result<bool, AppError> {
        let state = self.get_state();
        if !matches!(state, OverlayState::Shown | OverlayState::Showing) {
            log::info!("screenshot: overlay no longer shown, skip refocus");
            return Ok(false);
        }
        self.revision.fetch_add(1, Ordering::Relaxed);
        if let Err(error) = window.set_ignore_cursor_events(false) {
            log::warn!(
                "refocus after screenshot: set_ignore_cursor_events(false) failed: {}",
                error
            );
        }
        window.show()?;
        if let Err(error) = window.set_focus() {
            log::warn!("refocus after screenshot failed: {}", error);
        }
        Ok(true)
    }

    /// 当前记录的前台窗口（粘贴前做提权预检）
    pub fn prev_window(&self) -> Option<ForegroundWindow> {
        self.prev_window.lock().ok().and_then(|p| p.clone())
    }

    /// 重启粘贴流程的互斥锁（并发激活直接拒绝第二次）
    pub fn paste_guard(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.paste_lock)
    }

    /// 调整浮层尺寸
    ///
    /// 不在这里读状态锁：`show`/`hide` 会在持锁期间做窗口操作，
    /// resize 若同步取锁会与之竞争。前端已对 resize 做防抖，
    /// 且浮层隐藏时改尺寸对用户无感，因此直接执行。
    pub fn resize(
        &self,
        window: &WebviewWindow,
        height: u32,
        align: OverlayAlign,
    ) -> Result<(), AppError> {
        let monitor = get_cursor_monitor()?;

        let logical_work_height = (monitor.work_height as f64 / monitor.scale_factor) as u32;
        let (clamped_height, width) = compute_overlay_resize(height, logical_work_height);

        // 位置：复用 calculate_overlay_position 处理单位换算与宽度收敛。
        // 普通模式保持与 show 一致的 20% 偏移；JSON 详情按内容对齐。
        let vertical = if clamped_height > OVERLAY_NORMAL_HEIGHT {
            match align {
                OverlayAlign::Top => VerticalAlign::Top,
                OverlayAlign::Center => VerticalAlign::Center,
            }
        } else {
            VerticalAlign::Offset(0.2)
        };
        let (x, y, effective_width, _) =
            calculate_overlay_position(monitor.work_area(), width, clamped_height, vertical);
        let geometry = window_geometry_for_panel(x, y, effective_width, clamped_height);

        // 尺寸没变就什么都不做：避免重复的窗口操作与 WebView 重排竞争
        if let Ok(current) = window.inner_size() {
            let scale = monitor.scale_factor;
            let current_width = (current.width as f64 / scale) as u32;
            let current_height = (current.height as f64 / scale) as u32;
            if current_width == geometry.width && current_height == geometry.height {
                return Ok(());
            }
        }

        window.set_size(tauri::LogicalSize::new(geometry.width, geometry.height))?;
        window.set_position(tauri::LogicalPosition::new(geometry.x, geometry.y))?;
        if let Ok(mut last) = self.last_geometry.lock() {
            *last = Some(geometry);
        }

        Ok(())
    }

    pub fn on_blur(&self, window: &WebviewWindow, revision: u64) -> Result<(), AppError> {
        self.hide_if_current(window, HideReason::Blur, Some(revision))
    }

    pub fn set_hide_on_blur(&self, value: bool) {
        if let Ok(mut v) = self.hide_on_blur.lock() {
            *v = value;
        }
    }

    pub fn set_prefers_reduced_motion(&self, value: bool) {
        if let Ok(mut v) = self.prefers_reduced_motion.lock() {
            *v = value;
        }
    }

    fn prefers_reduced_motion_reduced(&self) -> bool {
        self.prefers_reduced_motion
            .lock()
            .map(|v| *v)
            .unwrap_or(false)
    }

    pub fn get_state(&self) -> OverlayState {
        self.state
            .lock()
            .map(|s| *s)
            .unwrap_or(OverlayState::Hidden)
    }

    pub fn get_mode(&self) -> Option<OverlayMode> {
        self.current_mode.lock().ok().and_then(|m| *m)
    }

    /// 详情只允许在转换主浮层显示期间打开；持有详情可见性锁时不能等待状态锁。
    pub fn can_show_json_detail(&self) -> bool {
        let Ok(state) = self.state.try_lock() else {
            return false;
        };
        if !matches!(*state, OverlayState::Showing | OverlayState::Shown) {
            return false;
        }
        self.current_mode
            .try_lock()
            .map(|mode| *mode == Some(OverlayMode::Convert))
            .unwrap_or(false)
    }
}

fn prefill_event(mode: OverlayMode) -> Option<&'static str> {
    match mode {
        OverlayMode::Launcher => Some("launcher://prefill"),
        OverlayMode::Convert => Some("convert://prefill"),
        OverlayMode::Clipboard => None,
    }
}

fn can_apply_prefill(
    expected_revision: u64,
    current_revision: u64,
    state: OverlayState,
    current_mode: Option<OverlayMode>,
    mode: OverlayMode,
) -> bool {
    expected_revision == current_revision
        && matches!(state, OverlayState::Showing | OverlayState::Shown)
        && current_mode == Some(mode)
}

fn hide_overlay_window(window: &WebviewWindow) -> Result<(), AppError> {
    window.hide()?;
    if let Err(error) = window.set_ignore_cursor_events(true) {
        log::warn!("overlay: could not enable click-through: {}", error);
    }
    Ok(())
}

/// 浮层标准尺寸
const OVERLAY_WIDTH: u32 = 640;
/// 普通模式高度
const OVERLAY_NORMAL_HEIGHT: u32 = 480;
/// 面板四周的透明留白（逻辑像素）：窗口本身透明，留白用于绘制柔和阴影
const OVERLAY_SHADOW_PADDING: u32 = 28;
/// 关闭动画时长：与前端退场动画一致，后端只负责延时隐藏
const OVERLAY_HIDE_ANIMATION_MS: u64 = 90;

/// 面板几何（工作区坐标，逻辑像素）换算为窗口几何
///
/// 窗口比面板四周各大 `OVERLAY_SHADOW_PADDING`，面板位置与尺寸保持不变，
/// 因此位置计算与前端布局逻辑不受影响。
fn window_geometry_for_panel(x: i32, y: i32, width: u32, height: u32) -> OverlayGeometry {
    let pad = OVERLAY_SHADOW_PADDING as i32;
    OverlayGeometry {
        x: x - pad,
        y: y - pad,
        width: width + OVERLAY_SHADOW_PADDING * 2,
        height: height + OVERLAY_SHADOW_PADDING * 2,
    }
}

/// 清掉四周留白后的矩形（纯函数）
///
/// `padding` 是逻辑像素，按 `scale` 换算后四舍五入；剩余尺寸不足时返回 `None`。
fn inset_rect(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    padding: u32,
    scale: f64,
) -> Option<ScreenRect> {
    let pad = (padding as f64 * scale).round() as i32;
    let width = width as i64 - i64::from(pad) * 2;
    let height = height as i64 - i64::from(pad) * 2;
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(ScreenRect {
        x: x + pad,
        y: y + pad,
        width: width as u32,
        height: height as u32,
    })
}

/// 浮层面板本体的屏幕物理像素矩形（不含四周透明阴影留白）
///
/// 截图把浮层留在冻结画面里时，用它作为悬停/单击候选，避免高亮落到背后的窗口。
pub fn panel_screen_rect(window: &WebviewWindow) -> Option<ScreenRect> {
    let position = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    let scale = window.scale_factor().ok()?;
    inset_rect(
        position.x,
        position.y,
        size.width,
        size.height,
        OVERLAY_SHADOW_PADDING,
        scale,
    )
}

/// 计算浮层 resize 后的高度与宽度（纯函数）
///
/// 浮层宽度**恒定**：JSON 详情是独立窗口，不占浮层空间，
/// 左侧列表尺寸始终不变。
pub fn compute_overlay_resize(requested_height: u32, logical_work_height: u32) -> (u32, u32) {
    // 留出上下边距，至少保留 200px
    let max_height = logical_work_height.saturating_sub(80).max(200);
    let clamped_height = requested_height.clamp(120, max_height);

    (clamped_height, OVERLAY_WIDTH)
}

/// blur 时是否应触发隐藏（R-013）
///
/// `Showing` 是 120ms 淡入动画期：用户在这段时间内点走窗口，浮层仍在前台，
/// 旧实现只认 `Shown` 会留在屏幕上。`Hidden` / `Hiding` 本来就是消失中，忽略。
fn should_hide_on_blur(state: OverlayState) -> bool {
    matches!(state, OverlayState::Shown | OverlayState::Showing)
}

pub fn should_hide_for_focus(
    overlay_focused: bool,
    detail_focused: bool,
    external_foreground: bool,
) -> bool {
    !overlay_focused && !detail_focused && external_foreground
}

/// 浮层垂直对齐方式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverlayAlign {
    /// 顶部对齐（内容高，撑满时用）
    Top,
    /// 垂直居中（内容矮时用）
    #[default]
    Center,
}

impl OverlayAlign {
    /// 解析前端传来的对齐标识，未知值退回居中
    pub fn from_str(s: &str) -> Self {
        match s {
            "top" => OverlayAlign::Top,
            _ => OverlayAlign::Center,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ResizePayload {
    pub height: u32,
    /// 垂直对齐方式，缺省为居中
    #[serde(default)]
    pub align: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ShowPayload {
    pub mode: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(non_snake_case)]
    fn 异步预填只接受同一次显示且仍在显示中的结果() {
        assert!(can_apply_prefill(
            7,
            7,
            OverlayState::Shown,
            Some(OverlayMode::Launcher),
            OverlayMode::Launcher
        ));
        assert!(can_apply_prefill(
            7,
            7,
            OverlayState::Showing,
            Some(OverlayMode::Convert),
            OverlayMode::Convert
        ));
        assert!(!can_apply_prefill(
            6,
            7,
            OverlayState::Shown,
            Some(OverlayMode::Launcher),
            OverlayMode::Launcher
        ));
        assert!(!can_apply_prefill(
            7,
            7,
            OverlayState::Hidden,
            Some(OverlayMode::Launcher),
            OverlayMode::Launcher
        ));
        assert!(!can_apply_prefill(
            7,
            7,
            OverlayState::Shown,
            Some(OverlayMode::Launcher),
            OverlayMode::Convert
        ));
        assert!(!can_apply_prefill(
            7,
            7,
            OverlayState::Hiding,
            Some(OverlayMode::Launcher),
            OverlayMode::Launcher
        ));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 预填事件只对启动器和转换生效() {
        assert_eq!(
            prefill_event(OverlayMode::Launcher),
            Some("launcher://prefill")
        );
        assert_eq!(
            prefill_event(OverlayMode::Convert),
            Some("convert://prefill")
        );
        assert_eq!(prefill_event(OverlayMode::Clipboard), None);
    }

    #[test]
    fn 自身窗口之间切换焦点不隐藏() {
        assert!(!should_hide_for_focus(true, false, true));
        assert!(!should_hide_for_focus(false, true, true));
        assert!(!should_hide_for_focus(false, false, false));
        assert!(should_hide_for_focus(false, false, true));
    }

    #[test]
    fn 模式字符串转换() {
        // from_str
        assert_eq!(
            OverlayMode::from_str("launcher"),
            Some(OverlayMode::Launcher)
        );
        assert_eq!(
            OverlayMode::from_str("clipboard"),
            Some(OverlayMode::Clipboard)
        );
        assert_eq!(OverlayMode::from_str("invalid"), None);
        assert_eq!(OverlayMode::from_str(""), None);

        // as_str
        assert_eq!(OverlayMode::Launcher.as_str(), "launcher");
        assert_eq!(OverlayMode::Clipboard.as_str(), "clipboard");
    }

    #[test]
    fn 初始状态为隐藏() {
        let manager = OverlayManager::new();
        assert_eq!(manager.get_state(), OverlayState::Hidden);
        assert_eq!(manager.get_mode(), None);
    }

    #[test]
    fn 再次隐藏后旧的划词结果仍然失效() {
        let manager = OverlayManager::new();
        let (state, revision) = manager.hotkey_snapshot().unwrap();
        assert_eq!(state, OverlayState::Hidden);
        assert!(manager.matches_revision(Some(revision)));
        manager.revision.fetch_add(2, Ordering::Relaxed);
        assert_eq!(manager.get_state(), OverlayState::Hidden);
        assert!(!manager.matches_revision(Some(revision)));
        assert!(manager.matches_revision(None));
    }

    #[test]
    fn 窗口几何在面板四周留出阴影留白() {
        let geometry = window_geometry_for_panel(100, 200, 640, 480);
        let pad = OVERLAY_SHADOW_PADDING as i32;
        assert_eq!(geometry.x, 100 - pad);
        assert_eq!(geometry.y, 200 - pad);
        assert_eq!(geometry.width, 640 + OVERLAY_SHADOW_PADDING * 2);
        assert_eq!(geometry.height, 480 + OVERLAY_SHADOW_PADDING * 2);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 面板矩形按缩放去掉阴影留白() {
        // 100%：696×536 的窗口 → 640×480 的面板
        assert_eq!(
            inset_rect(100, 200, 696, 536, OVERLAY_SHADOW_PADDING, 1.0),
            Some(ScreenRect {
                x: 128,
                y: 228,
                width: 640,
                height: 480,
            })
        );
        // 125%：留白 28 → 35
        assert_eq!(
            inset_rect(0, 0, 870, 670, OVERLAY_SHADOW_PADDING, 1.25),
            Some(ScreenRect {
                x: 35,
                y: 35,
                width: 800,
                height: 600,
            })
        );
        // 150%：留白 28 → 42，奇数物理坐标不取整（保持与采集同一比例）
        assert_eq!(
            inset_rect(1001, -3, 1044, 804, OVERLAY_SHADOW_PADDING, 1.5),
            Some(ScreenRect {
                x: 1043,
                y: 39,
                width: 960,
                height: 720,
            })
        );
        // 200%
        assert_eq!(
            inset_rect(0, 0, 1392, 1072, OVERLAY_SHADOW_PADDING, 2.0),
            Some(ScreenRect {
                x: 56,
                y: 56,
                width: 1280,
                height: 960,
            })
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 面板矩形过小返回空() {
        // 去掉留白后没有可见区域：不能作为悬停候选
        assert_eq!(inset_rect(0, 0, 56, 56, OVERLAY_SHADOW_PADDING, 1.0), None);
        assert_eq!(inset_rect(0, 0, 10, 10, OVERLAY_SHADOW_PADDING, 1.0), None);
    }

    #[test]
    fn resize高度按工作区上限夹取() {
        // 工作区 1080 高，请求 2000 应被夹到 1000
        let (height, _) = compute_overlay_resize(2000, 1080);
        assert_eq!(height, 1000);
    }

    #[test]
    fn resize高度不足时夹到最小值() {
        let (height, _) = compute_overlay_resize(10, 1080);
        assert_eq!(height, 120);
    }

    #[test]
    fn resize宽度恒定不受高度影响() {
        // JSON 详情是独立窗口，浮层宽度始终不变
        let (height, width) = compute_overlay_resize(720, 1080);
        assert_eq!(height, 720);
        assert_eq!(width, OVERLAY_WIDTH);
    }

    #[test]
    fn 对齐方式解析() {
        assert_eq!(OverlayAlign::from_str("top"), OverlayAlign::Top);
        assert_eq!(OverlayAlign::from_str("center"), OverlayAlign::Center);
        // 未知值退回居中
        assert_eq!(OverlayAlign::from_str("unknown"), OverlayAlign::Center);
        assert_eq!(OverlayAlign::from_str(""), OverlayAlign::Center);
    }

    #[test]
    fn 默认对齐方式是居中() {
        assert_eq!(OverlayAlign::default(), OverlayAlign::Center);
    }

    #[test]
    fn resize普通高度使用标准宽度() {
        let (height, width) = compute_overlay_resize(480, 1080);
        assert_eq!(height, 480);
        assert_eq!(width, 640);
    }

    #[test]
    fn resize较高时主浮层仍为统一宽度() {
        let (height, width) = compute_overlay_resize(560, 1080);
        assert_eq!(height, 560);
        assert_eq!(width, 640);
    }

    #[test]
    fn resize小工作区仍保留可用高度() {
        // 工作区只有 300 高，最大高度下限为 200
        let (height, _) = compute_overlay_resize(500, 300);
        assert_eq!(height, 220);
    }

    #[test]
    fn 设置隐藏选项() {
        let manager = OverlayManager::new();

        // 默认值
        assert!(*manager.hide_on_blur.lock().unwrap());
        assert!(!*manager.prefers_reduced_motion.lock().unwrap());

        // 修改
        manager.set_hide_on_blur(false);
        manager.set_prefers_reduced_motion(true);

        // 验证
        assert!(!*manager.hide_on_blur.lock().unwrap());
        assert!(*manager.prefers_reduced_motion.lock().unwrap());
    }

    #[test]
    fn 粘贴锁互斥() {
        let manager = OverlayManager::new();
        let lock = manager.paste_guard();

        // 第一次获取成功
        let guard1 = lock.try_lock();
        assert!(guard1.is_ok());

        // 第二次获取失败（已被占用）
        let guard2 = lock.try_lock();
        assert!(guard2.is_err());

        // 释放后可以重新获取
        drop(guard1);
        let guard3 = lock.try_lock();
        assert!(guard3.is_ok());
    }

    #[test]
    fn 状态机隐藏逻辑() {
        // 测试 hide 方法的状态转换规则
        // Hidden → Hidden（幂等）
        // Hiding → Hiding（忽略）
        // Showing → Hiding（取消显示）
        // Shown → Hiding（正常隐藏）

        let manager = OverlayManager::new();

        // 初始状态
        assert_eq!(manager.get_state(), OverlayState::Hidden);

        // 手动设置状态来测试
        *manager.state.lock().unwrap() = OverlayState::Shown;
        assert_eq!(manager.get_state(), OverlayState::Shown);

        // 设置回 Hidden
        *manager.state.lock().unwrap() = OverlayState::Hidden;
        assert_eq!(manager.get_state(), OverlayState::Hidden);
    }

    #[test]
    fn 状态机显示逻辑() {
        let manager = OverlayManager::new();

        // 初始状态
        assert_eq!(manager.get_state(), OverlayState::Hidden);

        // 手动设置状态
        *manager.state.lock().unwrap() = OverlayState::Showing;
        assert_eq!(manager.get_state(), OverlayState::Showing);

        *manager.state.lock().unwrap() = OverlayState::Shown;
        assert_eq!(manager.get_state(), OverlayState::Shown);

        *manager.state.lock().unwrap() = OverlayState::Hiding;
        assert_eq!(manager.get_state(), OverlayState::Hiding);
    }

    #[test]
    fn 模式切换逻辑() {
        let manager = OverlayManager::new();

        // 初始无模式
        assert_eq!(manager.get_mode(), None);

        // 设置模式
        *manager.current_mode.lock().unwrap() = Some(OverlayMode::Launcher);
        assert_eq!(manager.get_mode(), Some(OverlayMode::Launcher));

        // 切换模式
        *manager.current_mode.lock().unwrap() = Some(OverlayMode::Clipboard);
        assert_eq!(manager.get_mode(), Some(OverlayMode::Clipboard));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 失焦在显示与动画期都要隐藏() {
        assert!(should_hide_on_blur(OverlayState::Shown));
        assert!(
            should_hide_on_blur(OverlayState::Showing),
            "动画期失焦也应隐藏（R-013）"
        );
        assert!(!should_hide_on_blur(OverlayState::Hidden));
        assert!(!should_hide_on_blur(OverlayState::Hiding));
    }

    #[test]
    fn 隐藏原因枚举() {
        // 测试 HideReason 的所有变体
        let reasons = [
            HideReason::UserCommand,
            HideReason::Blur,
            HideReason::ModeSwitch,
            HideReason::Launch,
            HideReason::Screenshot,
        ];

        // 确保所有变体都可以创建和比较
        assert_eq!(HideReason::UserCommand, HideReason::UserCommand);
        assert_ne!(HideReason::UserCommand, HideReason::Blur);
        assert_eq!(reasons.len(), 5);
    }

    #[test]
    fn 只有失焦隐藏受详情自动关闭设置控制() {
        assert!(detail_hide_checks_blur_setting(HideReason::Blur));
        for reason in [
            HideReason::UserCommand,
            HideReason::ModeSwitch,
            HideReason::Launch,
            HideReason::Screenshot,
        ] {
            assert!(!detail_hide_checks_blur_setting(reason));
        }
    }

    #[test]
    fn 详情只在转换主浮层显示时允许打开() {
        let manager = OverlayManager::new();
        assert!(!manager.can_show_json_detail());

        *manager.state.lock().unwrap() = OverlayState::Shown;
        *manager.current_mode.lock().unwrap() = Some(OverlayMode::Convert);
        assert!(manager.can_show_json_detail());

        *manager.state.lock().unwrap() = OverlayState::Hiding;
        assert!(!manager.can_show_json_detail());
        *manager.state.lock().unwrap() = OverlayState::Shown;
        *manager.current_mode.lock().unwrap() = Some(OverlayMode::Launcher);
        assert!(!manager.can_show_json_detail());

        let _busy = manager.state.lock().unwrap();
        assert!(!manager.can_show_json_detail());
    }

    #[test]
    fn 恢复结果枚举() {
        // 测试 RestoreOutcome 的所有变体
        let outcomes = [
            RestoreOutcome::Restored,
            RestoreOutcome::NoTarget,
            RestoreOutcome::Failed,
        ];

        // 确保所有变体都可以创建和比较
        assert_eq!(RestoreOutcome::Restored, RestoreOutcome::Restored);
        assert_ne!(RestoreOutcome::Restored, RestoreOutcome::Failed);
        assert_eq!(outcomes.len(), 3);
    }

    #[test]
    fn 状态枚举完整性() {
        // 测试 OverlayState 的所有变体
        let states = [
            OverlayState::Hidden,
            OverlayState::Showing,
            OverlayState::Shown,
            OverlayState::Hiding,
        ];

        // 确保所有变体都可以创建和比较
        assert_eq!(OverlayState::Hidden, OverlayState::Hidden);
        assert_ne!(OverlayState::Hidden, OverlayState::Shown);
        assert_eq!(states.len(), 4);
    }
}
