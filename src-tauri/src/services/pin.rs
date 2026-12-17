// 贴图：把截图选区变成独立置顶窗口
//
// 每次贴图对应一个 `pin-<id>` 窗口；图像只在创建到 `pin_ready` 之间由后端持有，
// 之后释放（WebView 自己保留解码后的图）。退出应用即全部消失，不持久化。
//
// 截图期间所有贴图会被隐藏，避免被截进冻结画面、也避免盖住选区操作。

use crate::error::AppError;
use crate::models::PinPayload;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

/// 贴图窗口 label 前缀
pub const LABEL_PREFIX: &str = "pin-";

/// 前端解码完成前最多等这么久再显示窗口（避免白屏）
const REVEAL_TIMEOUT: Duration = Duration::from_millis(1500);

/// 单张 PNG base64 上限（与截图一致）
const MAX_PNG_BASE64_BYTES: usize = 44 * 1024 * 1024;

/// 组装 `pin-<id>` 窗口 label
pub fn label_for(id: u64) -> String {
    format!("{LABEL_PREFIX}{id}")
}

/// 从窗口 label 解析贴图 id
pub fn id_from_label(label: &str) -> Option<u64> {
    label.strip_prefix(LABEL_PREFIX)?.parse().ok()
}

/// 一张贴图的后端状态
struct Pin {
    payload: Option<PinPayload>,
    /// 是否已经显示过（首帧就绪或等待超时）
    shown: bool,
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    pins: HashMap<u64, Pin>,
}

/// 贴图管理器
#[derive(Default)]
pub struct PinManager {
    inner: Mutex<Inner>,
    /// 当前这批贴图是否因截图而隐藏（恢复时只处理这批）
    hidden_by_screenshot: AtomicBool,
}

impl PinManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// 创建贴图窗口，返回 pin_id
    ///
    /// `x/y` 是虚拟桌面的绝对物理坐标，`width/height` 是物理像素尺寸。
    /// 贴图窗口按物理像素定位/定尺寸，跨屏缩放不一致也不会错位。
    pub fn create(
        &self,
        app: &tauri::AppHandle,
        png_base64: String,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Result<u64, AppError> {
        if width == 0 || height == 0 {
            return Err(AppError::PinCreateFailed("选区尺寸为空".into()));
        }
        if png_base64.is_empty() || png_base64.len() > MAX_PNG_BASE64_BYTES {
            return Err(AppError::PinCreateFailed("图像数据无效".into()));
        }

        let id = {
            let mut inner = self.lock();
            inner.next_id = inner.next_id.wrapping_add(1);
            let id = inner.next_id;
            inner.pins.insert(
                id,
                Pin {
                    payload: Some(PinPayload {
                        pin_id: id,
                        png_base64,
                        width,
                        height,
                    }),
                    shown: false,
                },
            );
            id
        };

        let label = label_for(id);
        let window = match WebviewWindowBuilder::new(app, &label, WebviewUrl::default())
            .title("Quick 贴图")
            .inner_size(320.0, 240.0)
            .resizable(false)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .shadow(false)
            .focused(false)
            .visible(false)
            .build()
        {
            Ok(window) => window,
            Err(error) => {
                self.remove(id);
                log::error!("pin: create window {} failed: {}", label, error);
                return Err(AppError::PinCreateFailed(error.to_string()));
            }
        };

        if let Err(error) = window.set_position(PhysicalPosition::new(x, y)) {
            log::warn!("pin: set_position failed: {}", error);
        }
        if let Err(error) = window.set_size(PhysicalSize::new(width, height)) {
            log::warn!("pin: set_size failed: {}", error);
        }

        log::info!(
            "pin: created {} at ({}, {}) {}x{}",
            label,
            x,
            y,
            width,
            height
        );
        self.spawn_reveal_fallback(app, id, label);
        Ok(id)
    }

    /// 按 id 取图像（只有 pin_ready 之前有值）
    pub fn payload(&self, id: u64) -> Option<PinPayload> {
        self.lock()
            .pins
            .get(&id)
            .and_then(|pin| pin.payload.clone())
    }

    /// 前端首帧就绪：释放 base64 并显示窗口（幂等）
    pub fn reveal(&self, app: &tauri::AppHandle, id: u64) {
        let first = {
            let mut inner = self.lock();
            match inner.pins.get_mut(&id) {
                None => return,
                Some(pin) => {
                    pin.payload = None;
                    let first = !pin.shown;
                    pin.shown = true;
                    first
                }
            }
        };
        if !first {
            return;
        }
        if let Some(window) = app.get_webview_window(&label_for(id)) {
            if let Err(error) = crate::platform::focus::show_without_activating(&window) {
                log::warn!("pin: show window failed: {}", error);
                return;
            }
            log::info!("pin: revealed {}", id);
        }
    }

    /// 关闭贴图：删状态并销毁窗口
    pub fn close(&self, app: &tauri::AppHandle, id: u64) {
        self.remove(id);
        if let Some(window) = app.get_webview_window(&label_for(id)) {
            if let Err(error) = window.destroy() {
                log::warn!("pin: destroy {} failed: {}", id, error);
            }
        }
        log::info!("pin: closed {}", id);
    }

    /// 只删状态（窗口已被销毁时兜底）
    pub fn remove(&self, id: u64) {
        self.lock().pins.remove(&id);
    }

    /// 截图前隐藏所有已显示的贴图
    pub fn hide_all(&self, app: &tauri::AppHandle) {
        let labels = self.visible_labels();
        if labels.is_empty() {
            return;
        }
        self.hidden_by_screenshot.store(true, Ordering::SeqCst);
        for label in labels {
            if let Some(window) = app.get_webview_window(&label) {
                if let Err(error) = window.hide() {
                    log::warn!("pin: hide {} failed: {}", label, error);
                }
            }
        }
        log::info!("pin: hidden for screenshot");
    }

    /// 截图结束后恢复贴图；没有隐藏过则什么都不做
    pub fn show_all(&self, app: &tauri::AppHandle) {
        if !self.hidden_by_screenshot.swap(false, Ordering::SeqCst) {
            return;
        }
        for label in self.visible_labels() {
            if let Some(window) = app.get_webview_window(&label) {
                if let Err(error) = crate::platform::focus::show_without_activating(&window) {
                    log::warn!("pin: restore {} failed: {}", label, error);
                }
            }
        }
        log::info!("pin: restored after screenshot");
    }

    fn visible_labels(&self) -> Vec<String> {
        self.lock()
            .pins
            .iter()
            .filter(|(_, pin)| pin.shown)
            .map(|(id, _)| label_for(*id))
            .collect()
    }

    /// 前端迟迟不就绪时兜底显示，避免贴图窗口永远不出现
    fn spawn_reveal_fallback(&self, app: &tauri::AppHandle, id: u64, label: String) {
        let app = app.clone();
        std::thread::spawn(move || {
            let deadline = Instant::now() + REVEAL_TIMEOUT;
            loop {
                let Some(manager) = app.try_state::<PinManager>() else {
                    return;
                };
                match manager.lock().pins.get(&id) {
                    None => return,
                    Some(pin) if pin.shown => return,
                    Some(_) => {}
                }
                if Instant::now() >= deadline {
                    log::warn!("pin: {} not ready in time, showing anyway", label);
                    manager.reveal(&app, id);
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(non_snake_case)]
    fn 贴图label可往返解析() {
        let label = label_for(42);
        assert_eq!(label, "pin-42");
        assert_eq!(id_from_label(&label), Some(42));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 非贴图label不解析() {
        assert_eq!(id_from_label("overlay"), None);
        assert_eq!(id_from_label("pin-"), None);
        assert_eq!(id_from_label("pin-abc"), None);
    }
}
