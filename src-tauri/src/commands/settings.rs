// 设置 command
//
// 只做参数校验与编排；持久化在 services/storage.rs，副作用（热键 / 自启 / 粘贴选项）
// 在本文件编排。所有含阻塞的操作放在 spawn_blocking 内。

use crate::error::AppError;
use crate::models::Settings;
use crate::services::commands_io::{self, ImportDocument};
use crate::services::custom_commands;
use crate::services::hotkey::{HotkeyAction, HotkeyManager};
use crate::services::paste::PasteOptions;
use crate::services::settings_cache::SettingsCache;
use crate::services::storage::{ClipboardStorage, DbPath};
use std::path::PathBuf;
use tauri::{Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

/// 从受管状态取数据库路径
fn db_path<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, AppError> {
    app.try_state::<DbPath>()
        .map(|state| state.as_path().to_path_buf())
        .ok_or_else(|| AppError::Storage("database path is not configured".to_string()))
}

/// `settings://changed` 事件载荷
#[derive(serde::Serialize, Clone)]
struct SettingsChanged {
    keys: Vec<String>,
    /// 热键注册失败（供前端提示改绑）
    failed: Vec<String>,
    /// 其他副作用失败（已转成用户可读文案，直接展示）
    errors: Vec<String>,
    /// 非错误的提醒（如首次写入命令 PATH 后需重开终端）
    notices: Vec<String>,
}

/// 设置副作用执行结果
struct SideEffectReport {
    /// 改绑失败的热键 accelerator
    failed_hotkeys: Vec<String>,
    /// 非热键类失败（如开机自启），错误文案可直接展示
    errors: Vec<String>,
    /// 非错误的提醒文案
    notices: Vec<String>,
}

/// 读取设置
#[tauri::command]
pub async fn settings_get(app: tauri::AppHandle) -> Result<Settings, AppError> {
    let path = db_path(&app)?;
    let cache = app.state::<SettingsCache>().inner().clone();

    tauri::async_runtime::spawn_blocking(move || -> Result<Settings, AppError> {
        Ok(cache.get_or_load(&path))
    })
    .await
    .map_err(|e| AppError::Internal(format!("settings_get failed: {}", e)))?
}

/// 更新设置：与当前值合并后校验、保存，并应用副作用
#[tauri::command]
pub async fn settings_update(
    app: tauri::AppHandle,
    patch: serde_json::Value,
) -> Result<Settings, AppError> {
    let path = db_path(&app)?;

    tauri::async_runtime::spawn_blocking(move || -> Result<Settings, AppError> {
        let mut storage = ClipboardStorage::open_write_at(&path)?;

        // 先在事务外构造合并值并校验，避免脏值进入事务
        // 事务内会重读当前值并再次合并
        let (current, merged, changed) = storage.transaction_update_settings(|current| {
            let mut base = serde_json::to_value(current)
                .map_err(|e| AppError::Internal(format!("序列化设置失败：{}", e)))?;
            if let (Some(base_obj), Some(patch_obj)) = (base.as_object_mut(), patch.as_object()) {
                for (key, value) in patch_obj {
                    base_obj.insert(key.clone(), value.clone());
                }
            } else {
                return Err(AppError::SettingsInvalid("设置必须是对象".to_string()));
            }

            let merged: Settings = serde_json::from_value(base)
                .map_err(|_| AppError::SettingsInvalid("设置字段类型不正确".to_string()))?;
            merged.validate().map_err(AppError::SettingsInvalid)?;
            Ok(merged)
        })?;

        if changed.is_empty() {
            return Ok(current);
        }

        // 写库成功后同步内存缓存，热键路径下一次查询立即生效
        app.state::<SettingsCache>().set(merged.clone());
        let report = apply_side_effects(&app, &current, &merged, &changed)?;

        app.emit(
            "settings://changed",
            SettingsChanged {
                keys: changed,
                failed: report.failed_hotkeys.clone(),
                errors: report.errors.clone(),
                notices: report.notices.clone(),
            },
        )
        .map_err(|e| AppError::Internal(format!("广播设置变更失败：{}", e)))?;

        // 运行时占用导致热键没注册成功：单独通知，不阻断设置保存
        for accelerator in &report.failed_hotkeys {
            let _ = app.emit(
                "hotkey://failed",
                serde_json::json!({ "accelerator": accelerator }),
            );
        }

        Ok(merged)
    })
    .await
    .map_err(|e| AppError::Internal(format!("settings_update failed: {}", e)))?
}

/// 恢复默认设置（二次确认在前端做）
#[tauri::command]
pub async fn settings_reset(app: tauri::AppHandle) -> Result<Settings, AppError> {
    let default = Settings::default();
    let patch = serde_json::to_value(&default)
        .map_err(|e| AppError::Internal(format!("serialize defaults: {}", e)))?;

    settings_update(app, patch).await
}

/// 导出终端命令到文件
///
/// 直接从数据库读设置：读取失败必须报错，不能像缓存那样静默回退默认值
/// （否则用户会以为备份成功，实际导出的是空列表）。
#[tauri::command]
pub async fn commands_export(app: tauri::AppHandle, path: String) -> Result<(), AppError> {
    let db_path = db_path(&app)?;
    let path = PathBuf::from(path);

    tauri::async_runtime::spawn_blocking(move || -> Result<(), AppError> {
        let settings = ClipboardStorage::open_readonly_at(&db_path)
            .map_err(|error| {
                AppError::CommandsExportFailed(format!("打开设置库失败：{:?}", error))
            })?
            .try_load_settings()
            .map_err(AppError::CommandsExportFailed)?;
        let commands = settings.custom_commands;
        commands_io::write_export_file(&path, &commands).map_err(AppError::CommandsExportFailed)?;
        log::info!(
            "commands_export: {} commands -> {}",
            commands.len(),
            path.display()
        );
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("commands_export failed: {}", e)))?
}

/// 读取并校验导入文件；不落库，由前端预览确认后走 settings_update
///
/// 同时标出入口名会覆盖系统命令的条目，供预览弹层要求用户显式确认。
#[tauri::command]
pub async fn commands_import_read(
    app: tauri::AppHandle,
    path: String,
) -> Result<ImportDocument, AppError> {
    let db_path = db_path(&app)?;
    let cache = app.state::<SettingsCache>().inner().clone();
    let data_dir = db_path
        .parent()
        .map(|parent| parent.to_path_buf())
        .ok_or_else(|| AppError::Storage("database path has no parent".to_string()))?;
    let bin_dir = crate::platform::commands::bin_dir(&data_dir);
    let path = PathBuf::from(path);

    tauri::async_runtime::spawn_blocking(move || -> Result<ImportDocument, AppError> {
        let mut document =
            commands_io::read_import_file(&path).map_err(AppError::CommandsImportFailed)?;
        let local = cache.get_or_load(&db_path).custom_commands;
        document.shadowed = commands_io::shadowed_entries(&document.commands, &local, &bin_dir);
        log::info!(
            "commands_import_read: {} commands, {} issues, {} shadowed from {}",
            document.commands.len(),
            document.issues.len(),
            document.shadowed.len(),
            path.display()
        );
        Ok(document)
    })
    .await
    .map_err(|e| AppError::Internal(format!("commands_import_read failed: {}", e)))?
}

/// 应用设置副作用；返回热键失败与其它副作用失败（R-012）
fn apply_side_effects(
    app: &tauri::AppHandle,
    previous: &Settings,
    next: &Settings,
    changed: &[String],
) -> Result<SideEffectReport, AppError> {
    let mut report = SideEffectReport {
        failed_hotkeys: Vec::new(),
        errors: Vec::new(),
        notices: Vec::new(),
    };

    // 热键：逐个改绑（新键注册成功才注销旧键）
    for (action, before, after) in [
        (
            HotkeyAction::Launcher,
            previous.launcher_hotkey.as_str(),
            next.launcher_hotkey.as_str(),
        ),
        (
            HotkeyAction::Clipboard,
            previous.clipboard_hotkey.as_str(),
            next.clipboard_hotkey.as_str(),
        ),
        (
            HotkeyAction::Convert,
            previous.convert_hotkey.as_str(),
            next.convert_hotkey.as_str(),
        ),
        (
            HotkeyAction::Screenshot,
            previous.screenshot_hotkey.as_str(),
            next.screenshot_hotkey.as_str(),
        ),
    ] {
        let key = action.settings_key();
        if changed.iter().any(|item| item == key)
            && before != after
            && !rebind_one(app, action, after)?
        {
            report.failed_hotkeys.push(after.to_string());
        }
    }

    // 开机自启：失败不阻断保存，但要把失败告诉前端（R-012）
    if changed.contains(&"autostart".to_string()) && previous.autostart != next.autostart {
        let autolaunch = app.autolaunch();
        let result = if next.autostart {
            autolaunch.enable()
        } else {
            autolaunch.disable()
        };
        if let Err(e) = result {
            log::warn!("设置开机自启失败：{}", e);
            report
                .errors
                .push("开机自启设置未生效，请检查系统权限后重试".to_string());
        }
    }

    // 粘贴后还原开关：同步到 PasteOptions
    if changed.contains(&"restore_clipboard_after_paste".to_string()) {
        if let Some(options) = app.try_state::<PasteOptions>() {
            options.set_restore_after_paste(next.restore_clipboard_after_paste);
        }
    }

    // 终端命令宏：重建入口并确保 bin 目录在 PATH 中
    if changed.contains(&"custom_commands".to_string()) {
        match sync_custom_commands(app, next) {
            Ok(outcome) => {
                if outcome.path_added {
                    report.notices.push(
                        "已把命令目录加入 PATH，请重新打开 cmd / 终端后生效；之后增删改命令无需重启终端"
                            .to_string(),
                    );
                }
            }
            Err(error) => {
                log::warn!("sync custom commands failed: {}", error);
                report.errors.push(format!("终端命令未完全生效：{}", error));
            }
        }
    }

    Ok(report)
}

/// 重建 quick-cli 入口；失败只影响终端命令，不回滚设置保存
fn sync_custom_commands(
    app: &tauri::AppHandle,
    settings: &Settings,
) -> Result<custom_commands::SyncOutcome, String> {
    let data_dir = app
        .try_state::<DbPath>()
        .and_then(|path| path.as_path().parent().map(PathBuf::from))
        .or_else(|| ClipboardStorage::default_data_dir().ok())
        .ok_or_else(|| "无法定位数据目录".to_string())?;

    let mut extra_dirs = Vec::new();
    if let Ok(resource_dir) = app.path().resource_dir() {
        extra_dirs.push(resource_dir);
    }
    let source = custom_commands::locate_cli_source(&extra_dirs)
        .ok_or_else(|| "未找到 quick-cli 可执行文件，请重新安装 Quick".to_string())?;

    custom_commands::reconcile(&data_dir, &source, &settings.custom_commands)
}

/// 改绑单个热键；true=成功
fn rebind_one(
    app: &tauri::AppHandle,
    action: HotkeyAction,
    accelerator: &str,
) -> Result<bool, AppError> {
    let manager = app.state::<HotkeyManager>();
    manager.rebind(app, action, accelerator)
}
