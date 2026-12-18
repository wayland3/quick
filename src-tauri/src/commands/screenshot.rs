// 截图 IPC
//
// 命令只做参数校验与编排，采集/状态在 services::screenshot。

use crate::error::AppError;
use crate::models::ScreenshotPayload;
use crate::platform::clipboard::{ClipboardContent, ImageFormat};
use crate::services::screenshot::{decode_png_base64, ScreenshotManager, WINDOW_LABEL};
use std::path::PathBuf;
use tauri::Manager;

#[tauri::command]
pub async fn screenshot_payload(
    app: tauri::AppHandle,
    shot_id: u64,
) -> Result<Option<ScreenshotPayload>, AppError> {
    Ok(app.state::<ScreenshotManager>().payload(shot_id))
}

#[tauri::command]
pub async fn screenshot_ui_ready(app: tauri::AppHandle, shot_id: u64) -> Result<(), AppError> {
    app.state::<ScreenshotManager>().mark_ready(shot_id);
    Ok(())
}

#[tauri::command]
pub async fn screenshot_copy(
    app: tauri::AppHandle,
    shot_id: u64,
    png_base64: String,
) -> Result<(), AppError> {
    let manager = app.state::<ScreenshotManager>();
    if !manager.contains(shot_id) {
        log::debug!("screenshot_copy: stale shot {}", shot_id);
        return Ok(());
    }

    let png = decode_png_base64(&png_base64)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::platform::clipboard::write_clipboard_content(&ClipboardContent::Image {
            data: png,
            format: ImageFormat::Png,
        })
    })
    .await
    .map_err(|error| AppError::Internal(format!("clipboard task failed: {}", error)))??;

    if !manager.contains(shot_id) {
        log::warn!(
            "screenshot_copy: shot {} cancelled during clipboard write",
            shot_id
        );
        return Ok(());
    }
    manager.finish(&app, shot_id)
}

#[tauri::command]
pub async fn screenshot_save(
    app: tauri::AppHandle,
    shot_id: u64,
    png_base64: String,
    path: String,
) -> Result<(), AppError> {
    let manager = app.state::<ScreenshotManager>();
    if !manager.contains(shot_id) {
        log::debug!("screenshot_save: stale shot {}", shot_id);
        return Ok(());
    }

    let png = decode_png_base64(&png_base64)?;
    let path = PathBuf::from(path);
    if path.file_name().is_none() {
        return Err(AppError::ScreenshotSaveFailed("保存路径为空".into()));
    }

    tauri::async_runtime::spawn_blocking(move || {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                return Err(AppError::ScreenshotSaveFailed(format!(
                    "目录不存在：{}",
                    parent.display()
                )));
            }
        }
        std::fs::write(&path, png).map_err(|error| {
            AppError::ScreenshotSaveFailed(format!("写入 {} 失败：{}", path.display(), error))
        })
    })
    .await
    .map_err(|error| AppError::Internal(format!("save task failed: {}", error)))??;

    if !manager.contains(shot_id) {
        log::warn!(
            "screenshot_save: shot {} cancelled during file write",
            shot_id
        );
        return Ok(());
    }
    manager.finish(&app, shot_id)
}

#[tauri::command]
pub async fn screenshot_cancel(app: tauri::AppHandle, shot_id: u64) -> Result<(), AppError> {
    app.state::<ScreenshotManager>().finish(&app, shot_id)
}

/// 保存对话框打开期间暂停失焦取消
///
/// 原生存档对话框不是 topmost；截图窗口是全屏 `always_on_top`，会把对话框
/// 盖在后面并把它变成「看不见的模态」。所以打开对话框时临时取消置顶，
/// 关闭后再恢复并把焦点还给截图窗口。
#[tauri::command]
pub async fn screenshot_set_modal(app: tauri::AppHandle, active: bool) -> Result<(), AppError> {
    app.state::<ScreenshotManager>().set_modal(active);
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        if let Err(error) = window.set_always_on_top(!active) {
            log::warn!("screenshot_set_modal: set_always_on_top failed: {}", error);
        }
    }
    // 浮层/详情同样是 topmost：不一起降级会压在原生对话框上面，变成「看不见的模态」
    for label in ["overlay", crate::services::jsondetail::DETAIL_WINDOW_LABEL] {
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        if !window.is_visible().unwrap_or(false) {
            continue;
        }
        if let Err(error) = window.set_always_on_top(!active) {
            log::warn!(
                "screenshot_set_modal: {} set_always_on_top failed: {}",
                label,
                error
            );
        }
    }
    if !active {
        // 先恢复截图窗口置顶再聚焦，保证它仍压在浮层之上
        if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
            if let Err(error) = window.set_focus() {
                log::warn!("screenshot_set_modal: restore focus failed: {}", error);
            }
        }
    }
    log::info!("screenshot: dialog mode={}", active);
    Ok(())
}
