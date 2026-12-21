// 骨架阶段允许未使用代码，后续任务会逐步接入
#![allow(dead_code)]

pub mod cli;
pub mod command_macros;
mod commands;
mod error;
mod models;
pub mod platform;
mod services;

use services::hotkey::{HotkeyAction, HotkeyManager, SettingsHotkey};
use services::window::OverlayManager;
use tauri::{Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // panic 兜底记录：默认 hook 只能打到 stderr，Windows 托盘程序看不到，
    // 落到日志文件便于事后排查（AGENTS.md §2 #5「关键流程记录日志」）。
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {}", info);
        default_hook(info);
    }));

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                // 截图进行中不抢前台
                if services::screenshot::is_active(&app) {
                    return;
                }
                if let Some(window) = app.get_webview_window("overlay") {
                    if let Err(error) = app.state::<OverlayManager>().reveal_launcher(&window) {
                        log::warn!("single-instance overlay show failed: {}", error);
                    }
                }
            });
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_log::Builder::new()
                // 用 targets 覆盖默认值：默认已含 LogDir，再追加一个同目录 Folder
                // 会让每行日志写两遍，两个 rotator 还会互相删文件
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Folder {
                        path: dirs::data_local_dir()
                            .unwrap_or_else(|| std::path::PathBuf::from("."))
                            .join("quick")
                            .join("logs"),
                        file_name: Some("quick".to_string()),
                    }),
                ])
                // 默认 40KB + KeepOne 会在几小时内删掉历史，排查问题拿不到日志。
                // 单文件 5MB、保留 3 份归档（不含当前文件），磁盘上限约 20MB。
                .max_file_size(5 * 1024 * 1024)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(3))
                // 日志时间戳用本地时区，避免和 LastWriteTime / 用户描述对不上
                .timezone_strategy(tauri_plugin_log::TimezoneStrategy::UseLocal)
                .level(log::LevelFilter::Info)
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::app_ping,
            commands::autostart_enable,
            commands::autostart_disable,
            commands::autostart_is_enabled,
            commands::overlay_show,
            commands::overlay_hide,
            commands::overlay_resize,
            commands::json_detail_show,
            commands::json_detail_hide,
            commands::json_detail_move,
            commands::json_detail_content,
            commands::hotkey_status,
            commands::hotkey_probe,
            commands::hotkey_rebind,
            commands::hotkey_suspend,
            commands::hotkey_resume,
            commands::app_data_dir,
            commands::app_data_dir_open,
            commands::clipboard::clipboard_list,
            commands::clipboard::clipboard_get,
            commands::clipboard::clipboard_set_pinned,
            commands::clipboard::clipboard_delete,
            commands::clipboard::clipboard_clear,
            commands::clipboard::clipboard_activate,
            commands::clipboard::clipboard_set_restore_after_paste,
            commands::screenshot::screenshot_payload,
            commands::screenshot::screenshot_ui_ready,
            commands::screenshot::screenshot_copy,
            commands::screenshot::screenshot_save,
            commands::screenshot::screenshot_cancel,
            commands::screenshot::screenshot_set_modal,
            commands::pin::pin_create,
            commands::pin::pin_payload,
            commands::pin::pin_ready,
            commands::pin::pin_close,
            commands::settings::settings_get,
            commands::settings::settings_update,
            commands::settings::settings_reset,
            commands::settings::commands_export,
            commands::settings::commands_import_read,
            commands::launcher::app_index_rebuild,
            commands::launcher::launcher_query,
            commands::launcher::launcher_execute,
            commands::convert::convert_query,
            commands::convert::convert_copy,
            commands::convert::convert_selection,
        ])
        .manage(OverlayManager::new())
        .manage(services::screenshot::ScreenshotManager::new())
        .manage(services::pin::PinManager::new())
        .manage(services::convert_session::ConvertSession::new())
        .manage(services::jsondetail::DetailContent::default())
        .manage(services::jsondetail::DetailVisibilityGate::default())
        .manage(services::settings_cache::SettingsCache::new())
        .manage(services::launcher_cache::LauncherCache::new())
        .manage(HotkeyManager::new())
        .manage(services::paste::PasteOptions::new())
        .manage(services::appindex::IndexRebuildLock::default())
        .manage(commands::launcher::LaunchGuard::default())
        .on_window_event(|window, event| {
            // 贴图窗口：销毁时兜底清理状态（正常关闭由 pin_close 处理）
            if let Some(id) = services::pin::id_from_label(window.label()) {
                if matches!(event, tauri::WindowEvent::Destroyed) {
                    if let Some(manager) =
                        window.app_handle().try_state::<services::pin::PinManager>()
                    {
                        manager.remove(id);
                    }
                }
                return;
            }

            if window.label() == services::screenshot::WINDOW_LABEL {
                match event {
                    tauri::WindowEvent::Focused(false) => {
                        if let Some(manager) =
                            window.app_handle().try_state::<services::screenshot::ScreenshotManager>()
                        {
                            manager.on_blur(window.app_handle());
                        }
                    }
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        // Alt+F4 / WM 关闭 = 取消，不销毁窗口（下次复用）
                        api.prevent_close();
                        if let Some(manager) =
                            window.app_handle().try_state::<services::screenshot::ScreenshotManager>()
                        {
                            manager.cancel(window.app_handle());
                        }
                    }
                    _ => {}
                }
                return;
            }

            // 等焦点切换结束后再检查，详情窗口与浮层之间切换不算失焦。
            if matches!(window.label(), "overlay" | "json-detail")
                && matches!(event, tauri::WindowEvent::Focused(false))
            {
                // 截图期间浮层留在冻结画面里：失焦是截图窗口接管前台导致的，
                // 不能按失焦隐藏（否则面板会被卸载、截图结束后回不到原状态）
                if services::screenshot::is_active(window.app_handle()) {
                    log::debug!("overlay blur hide skipped during screenshot");
                    return;
                }
                let app = window.app_handle().clone();
                let revision = app.state::<OverlayManager>().revision();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    // 防御：80ms 内可能已经进入截图
                    if services::screenshot::is_active(&app) {
                        return;
                    }
                    let overlay = app.get_webview_window("overlay");
                    let detail = app.get_webview_window("json-detail");
                    let overlay_focused = overlay
                        .as_ref()
                        .and_then(|w| w.is_focused().ok())
                        .unwrap_or(false);
                    let detail_focused = detail
                        .as_ref()
                        .and_then(|w| w.is_focused().ok())
                        .unwrap_or(false);
                    if let Some(webview) = overlay {
                        let external_foreground =
                            platform::focus::foreground_is_outside(&webview, detail.as_ref())
                                .unwrap_or(false);
                        if services::window::should_hide_for_focus(
                            overlay_focused,
                            detail_focused,
                            external_foreground,
                        ) {
                            let manager = app.state::<OverlayManager>();
                            if let Err(error) = manager.on_blur(&webview, revision) {
                                log::warn!("overlay blur hide failed: {}", error);
                            }
                        }
                    }
                });
            }
        })
        .setup(|app| {
            log::info!("Quick starting");
            services::tray::setup_tray(app.handle())?;
            if let Err(error) = services::jsondetail::ensure_detail_window(app.handle()) {
                log::warn!("json detail window unavailable: {}", error);
            }
            // 预创建截图窗口：首次截图不必再等 WebView 初始化与首帧合成
            if let Err(error) = services::screenshot::warm_up(app.handle()) {
                log::warn!("screenshot warm-up failed: {}", error);
            }

            // 数据库路径必须最先就绪：启动注册热键/自启对账都要读 settings
            let db_path = match services::storage::DbPath::resolve() {
                Ok(db_path) => {
                    let path = db_path.as_path().to_path_buf();
                    app.manage(db_path);
                    path
                }
                Err(e) => {
                    log::error!("failed to resolve database path: {}", e);
                    return Ok(());
                }
            };

            // 读取存储设置（非法/损坏时内部回退默认；DB 打不开也不阻断启动）
            let settings = match services::storage::ClipboardStorage::open_readonly_at(&db_path) {
                Ok(storage) => storage.load_settings(),
                Err(e) => {
                    log::warn!("failed to load settings at startup, using defaults: {}", e);
                    crate::models::Settings::default()
                }
            };
            // 热键路径上的查询直接读内存缓存，不再逐次打开 SQLite
            app.state::<services::settings_cache::SettingsCache>()
                .set(settings.clone());

            // 终端命令宏：启动时对账 CLI、同名入口和用户 PATH。
            // 失败不阻断启动；用户可在设置页看到保存时的同步错误。
            let data_dir = db_path.parent().map(std::path::Path::to_path_buf);
            let mut extra_dirs = Vec::new();
            if let Ok(resource_dir) = app.path().resource_dir() {
                extra_dirs.push(resource_dir);
            }
            match (
                data_dir,
                services::custom_commands::locate_cli_source(&extra_dirs),
            ) {
                (Some(data_dir), Some(source)) => {
                    match services::custom_commands::reconcile(
                        &data_dir,
                        &source,
                        &settings.custom_commands,
                    ) {
                        Ok(outcome) if outcome.path_added => log::info!(
                            "custom commands: added bin dir to user PATH; already-open terminals need reopen"
                        ),
                        Ok(_) => {}
                        Err(error) => {
                            log::warn!("sync custom commands at startup failed: {}", error)
                        }
                    }
                }
                (Some(_), None) => {
                    log::warn!("quick-cli not found, terminal commands unavailable")
                }
                (None, _) => {}
            }

            // 启动热键：按存储设置注册，单个失败回退默认键；不中断启动
            let hotkey_manager = app.state::<HotkeyManager>();
            let startup_failed =
                register_startup_hotkeys(app.handle(), &hotkey_manager, &settings)?;
            for accelerator in &startup_failed {
                let _ = app.emit(
                    "hotkey://failed",
                    serde_json::json!({ "accelerator": accelerator }),
                );
            }
            // 浮层启动时不可见，事件没人看得到，补一个系统通知
            if let Err(e) = services::notify::notify_hotkey_failed(app.handle(), &startup_failed) {
                log::warn!("notify hotkey failure failed: {}", e);
            }

            // 开机自启对账：以 settings 为准应用一次（外部禁用后重启会自动校正）
            let autolaunch = app.autolaunch();
            let reconcile = if settings.autostart {
                autolaunch.enable()
            } else {
                autolaunch.disable()
            };
            if let Err(e) = reconcile {
                log::warn!("autostart reconcile failed: {}", e);
            }

            // 粘贴还原开关：启动时同步到进程内选项
            if let Some(options) = app.try_state::<services::paste::PasteOptions>() {
                options.set_restore_after_paste(settings.restore_clipboard_after_paste);
            }

            // 粘贴抑制状态：监听线程与 clipboard_activate 共享
            let suppression = services::clipboard::PasteSuppression::new();
            app.manage(suppression.handle());

            // 启动剪贴板监听；monitor 必须交给 AppState 持有，否则线程会被立即回收
            match services::clipboard::ClipboardMonitor::start(
                app.handle().clone(),
                suppression,
            ) {
                Ok(monitor) => {
                    app.manage(monitor);
                }
                Err(e) => {
                    log::error!("clipboard monitor failed to start: {}", e);
                }
            }

            // 应用索引：后台线程启动即建一次；之后不轮询，靠启动器 `> 重建索引` 手动触发
            let rebuild_lock = app
                .state::<services::appindex::IndexRebuildLock>()
                .inner()
                .clone();
            let launcher_cache = app
                .state::<services::launcher_cache::LauncherCache>()
                .inner()
                .clone();
            app.manage(services::appindex::IndexRefresher::start(
                db_path.clone(),
                rebuild_lock,
                launcher_cache,
            ));

            // 翻译服务：懒加载词典，资源目录在 resources/dictionaries
            let resource_dir = app
                .path()
                .resolve("resources/dictionaries", tauri::path::BaseDirectory::Resource)
                .unwrap_or_else(|_| {
                    // dev 模式回退到 CARGO_MANIFEST_DIR
                    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("resources/dictionaries")
                });
            app.manage(services::translate::TranslateService::new(resource_dir));

            Ok(())
        })
        .run(tauri::generate_context!())
        // 启动期不可恢复错误（事件循环建立失败），按 AGENTS.md §2 #3 允许 panic
        .expect("error while running tauri application");
}

/// 启动时按存储设置注册热键
///
/// 每个动作先注册设置中的键；失败（被占用/无效）则回退该动作的默认键。
/// 返回最终仍注册失败的键列表（正常为空）。
fn register_startup_hotkeys(
    app: &tauri::AppHandle,
    manager: &HotkeyManager,
    settings: &crate::models::Settings,
) -> Result<Vec<String>, crate::error::AppError> {
    let mut failed: Vec<String> = Vec::new();
    for action in HotkeyAction::ALL {
        let configured = settings.hotkey(action);
        let default = action.default_accelerator();
        if let Ok(true) = manager.rebind(app, action, configured) {
            continue;
        }

        // 配置键与默认键相同（用户没改过且默认键被占用）时跳过回退：
        // 对同一个键再注册一次没有意义，还会产生重复的失败记录（R-010）
        let fallback_attempted = configured != default;
        let fallback_ok = if fallback_attempted {
            manager.rebind(app, action, default)?
        } else {
            false
        };
        failed.extend(failure_records(
            configured,
            default,
            fallback_attempted,
            fallback_ok,
        ));
    }

    Ok(failed)
}

/// 注册失败后的待提示键列表（纯函数，锁定 R-010 的去重语义）
///
/// - 配置键 == 默认键：只记配置键一次（未回退）
/// - 配置键 != 默认键且回退也失败：默认键与配置键各记一次（互不相同）
/// - 配置键 != 默认键且回退成功：只记配置键（提示用户改绑）
fn failure_records(
    configured: &str,
    default: &str,
    fallback_attempted: bool,
    fallback_ok: bool,
) -> Vec<String> {
    let mut records = Vec::new();
    if fallback_attempted && !fallback_ok {
        records.push(default.to_string());
    }
    if !records.iter().any(|key| key == configured) {
        records.push(configured.to_string());
    }
    records
}

#[cfg(test)]
mod tests {
    use super::failure_records;

    #[test]
    #[allow(non_snake_case)]
    fn 配置键等于默认键时只记一次() {
        // 默认键被占用、用户没改过：旧实现会同时记默认键与配置键（同一字符串两次）
        let records = failure_records("Alt+Space", "Alt+Space", false, false);
        assert_eq!(records, vec!["Alt+Space".to_string()]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 回退默认键也失败时两条都记() {
        let records = failure_records("Ctrl+Shift+K", "Alt+Space", true, false);
        assert_eq!(
            records,
            vec!["Alt+Space".to_string(), "Ctrl+Shift+K".to_string()]
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 回退成功时只提示配置键() {
        let records = failure_records("Ctrl+Shift+K", "Alt+Space", true, true);
        assert_eq!(records, vec!["Ctrl+Shift+K".to_string()]);
    }
}
