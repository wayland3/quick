// 贴图 IPC
//
// 命令只做参数校验与编排，窗口与图像状态在 services::pin。

use crate::error::AppError;
use crate::models::PinPayload;
use crate::services::pin::PinManager;
use crate::services::screenshot::ScreenshotManager;
use tauri::Manager;

/// 创建贴图
///
/// `x/y/width/height` 是相对截图画面的**物理像素**裁剪框，后端加上显示器原点。
///
/// 必须是 async + spawn_blocking：同步命令运行在主线程，而
/// `WebviewWindowBuilder::build()` 会等待主线程，直接调用会死锁。
#[tauri::command]
pub async fn pin_create(
    app: tauri::AppHandle,
    shot_id: u64,
    png_base64: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<u64, AppError> {
    let (abs_x, abs_y) = {
        let screenshot = app.state::<ScreenshotManager>();
        if !screenshot.contains(shot_id) {
            return Err(AppError::PinCreateFailed("截图已结束".into()));
        }
        let monitor = screenshot
            .monitor_for(shot_id)
            .ok_or_else(|| AppError::PinCreateFailed("截图已结束".into()))?;
        (monitor.x + x, monitor.y + y)
    };

    log::info!(
        "pin: create requested shot={} at ({}, {}) {}x{}",
        shot_id,
        abs_x,
        abs_y,
        width,
        height
    );

    let app_handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app_handle.state::<PinManager>().create(
            &app_handle,
            png_base64,
            abs_x,
            abs_y,
            width,
            height,
        )
    })
    .await
    .map_err(|error| AppError::PinCreateFailed(format!("贴图任务失败：{}", error)))?
}

/// 贴图窗口拉取图像
#[tauri::command]
pub async fn pin_payload(
    app: tauri::AppHandle,
    pin_id: u64,
) -> Result<Option<PinPayload>, AppError> {
    Ok(app.state::<PinManager>().payload(pin_id))
}

/// 贴图窗口首帧就绪：显示窗口并释放后端 base64
#[tauri::command]
pub async fn pin_ready(app: tauri::AppHandle, pin_id: u64) -> Result<(), AppError> {
    app.state::<PinManager>().reveal(&app, pin_id);
    Ok(())
}

/// 关闭贴图（Esc / 程序调用）
#[tauri::command]
pub async fn pin_close(app: tauri::AppHandle, pin_id: u64) -> Result<(), AppError> {
    app.state::<PinManager>().close(&app, pin_id);
    Ok(())
}
