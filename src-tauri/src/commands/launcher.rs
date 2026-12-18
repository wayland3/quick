// 启动器相关 command：应用索引重建
//
// 索引扫描与落库都是阻塞操作（COM / SQLite），统一放到 spawn_blocking，
// 避免占用 async 运行时线程。

use crate::error::AppError;
use crate::models::{AppIndexRebuildResult, LauncherQueryResult};
use crate::services::appindex::{rebuild_index, IndexRebuildLock};
use crate::services::commands::BuiltinCommand;
use crate::services::launcher_cache::LauncherCache;
use crate::services::ranking::{self, DEFAULT_LIMIT, MAX_LIMIT};
use crate::services::settings_cache::SettingsCache;
use crate::services::storage::{ClipboardStorage, DbPath};
use crate::services::window::{HideReason, OverlayManager};
use tauri::Manager;

/// 全量重建应用索引，返回写入条数（内容未变化时跳过写库）
#[tauri::command]
pub async fn app_index_rebuild(app: tauri::AppHandle) -> Result<AppIndexRebuildResult, AppError> {
    let db_path = app
        .try_state::<DbPath>()
        .map(|state| state.as_path().to_path_buf())
        .ok_or_else(|| AppError::Storage("数据库尚未就绪".to_string()))?;
    let lock = app
        .try_state::<IndexRebuildLock>()
        .map(|state| state.inner().clone())
        .unwrap_or_default();

    let cache = app.state::<LauncherCache>().inner().clone();
    let count = tauri::async_runtime::spawn_blocking(move || -> Result<usize, AppError> {
        let count = rebuild_index(&db_path, &lock)?;
        if let Err(error) = cache.reload(&db_path) {
            log::warn!("launcher cache reload after rebuild failed: {}", error);
        }
        Ok(count)
    })
    .await
    .map_err(|error| AppError::Internal(format!("app index rebuild join failed: {}", error)))??;

    Ok(AppIndexRebuildResult { count })
}

/// 启动器结果总条数：计算 / 应用 / 本地翻译 / 搜索共享
const TOTAL_LAUNCHER_ITEMS: usize = 10;
/// 搜索引擎上限（与设置校验一致）
const MAX_SEARCH_ENGINES: usize = 3;
/// 预算被工具行占满时，应用至少保留的条数
const MIN_APP_ITEMS: usize = 3;

/// 应用可占的条数：先给计算 / 本地翻译 / 搜索留位
///
/// 整句翻译行不在这个预算里，出现时作为额外的第 11 行。
fn compute_apps_cap(utility_cost: usize) -> usize {
    TOTAL_LAUNCHER_ITEMS
        .saturating_sub(utility_cost)
        .max(MIN_APP_ITEMS)
}

/// 是否追加「浏览器翻译」行
///
/// 只在开关开启、未命中计算、本地词典未命中、输入像句子时出现：
/// 命中本地词典时已有本地翻译行，不重复；单词/短语继续走本地词典与搜索。
fn web_translate_visible(enabled: bool, calc_hit: bool, local_hit: bool, query: &str) -> bool {
    let trimmed = query.trim();
    enabled
        && !calc_hit
        && !local_hit
        && !trimmed.is_empty()
        && trimmed.chars().count() <= crate::services::translate::MAX_WEB_TRANSLATE_CHARS
        && crate::services::translate::looks_like_sentence(trimmed)
}

/// 查询启动器结果
#[tauri::command]
pub async fn launcher_query(
    app: tauri::AppHandle,
    query: String,
    limit: Option<usize>,
    from_prefill: Option<bool>,
) -> Result<LauncherQueryResult, AppError> {
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

    // 检查是否是内置命令查询（以 ">" 开头）
    if query.trim().starts_with('>') {
        return query_builtin_commands(&query, limit);
    }

    let db_path = app
        .try_state::<DbPath>()
        .map(|state| state.as_path().to_path_buf())
        .ok_or_else(|| AppError::Storage("数据库尚未就绪".to_string()))?;
    let launcher_cache = app.state::<LauncherCache>().inner().clone();
    let settings_cache = app.state::<SettingsCache>().inner().clone();
    let cache_db_path = db_path.clone();

    // 从内存缓存读索引快照与设置；仅首次 / 重建后回源数据库
    let (snapshot, settings) =
        tauri::async_runtime::spawn_blocking(move || -> Result<_, AppError> {
            let snapshot = launcher_cache.snapshot(&cache_db_path)?;
            let settings = settings_cache.get_or_load(&cache_db_path);
            Ok((snapshot, settings))
        })
        .await
        .map_err(|error| AppError::Internal(format!("launcher cache join failed: {}", error)))??;

    let calc_enable = settings.calc_enabled;
    let translate_enable = settings.translate_enabled;
    let translate_web_enable = settings.translate_web_enabled;
    let search_enable = settings.search_enabled;
    let app_limit = settings.launcher_app_limit as usize;
    let search_engines = settings.search_engines.clone();

    // 计算器：命中时置顶，并抑制翻译/搜索行（保证 Enter 默认复制结果）。
    // 划词预填的文本往往是电话/日期/编号，用户编辑后才参与计算。
    let calc = if calc_enable && !from_prefill.unwrap_or(false) {
        crate::services::calc::evaluate(&query)
    } else {
        None
    };
    if let Some(calc) = &calc {
        log::debug!("launcher calc hit: {} = {}", calc.expression, calc.value);
    }
    let calc_hit = calc.is_some();

    // 获取翻译服务引用（在 spawn_blocking 外）
    // 先在闭包外完成翻译查询，避免生命周期问题；命中计算时跳过词典查询
    let local_translation = if translate_enable && !calc_hit && !query.trim().is_empty() {
        let translate_service = app.try_state::<crate::services::translate::TranslateService>();
        translate_service.and_then(|service| {
            service.translate(&query).map(|t| {
                t.phonetic
                    .map(|p| format!("[{}] {}", p, t.definitions))
                    .unwrap_or(t.definitions)
            })
        })
    } else {
        None
    };

    // 整句翻译只给浏览器入口：本地词典命中时已有本地翻译行，不重复出两条
    let web_translate = web_translate_visible(
        translate_web_enable,
        calc_hit,
        local_translation.is_some(),
        &query,
    );

    let result = tauri::async_runtime::spawn_blocking(move || {
        use crate::models::{LauncherItem, LauncherKind};

        // 计算 / 应用 / 本地翻译 / 搜索共享 10 条；整句翻译作为额外一行，不占预算
        let calc_cost = if calc_hit { 1 } else { 0 };
        // 本地词典命中才真正出一行，未命中不再白扣一个位置
        let translate_cost = usize::from(local_translation.is_some());
        let search_cost = if search_enable && !calc_hit {
            search_engines.len().min(MAX_SEARCH_ENGINES)
        } else {
            0
        };
        let apps_cap = compute_apps_cap(calc_cost + translate_cost + search_cost);
        let apps_limit = app_limit.min(apps_cap).min(limit);

        let mut apps = ranking::rank_apps(
            &query,
            snapshot.rows.as_slice(),
            snapshot.usage.as_ref(),
            now_ms(),
            apps_limit,
        );
        // icon 存的是缓存相对路径，前端 convertFileSrc 需要绝对路径
        if let Some(data_dir) = db_path.parent() {
            for item in apps.iter_mut() {
                if let Some(relative) = &item.icon {
                    item.icon = Some(data_dir.join(relative).to_string_lossy().into_owned());
                }
            }
        }

        let mut items: Vec<LauncherItem> = Vec::with_capacity(apps.len() + 3);
        if let Some(calc) = calc {
            items.push(LauncherItem {
                key: format!("calc:{}", calc.expression),
                title: calc.value,
                subtitle: Some("复制计算结果".to_string()),
                kind: LauncherKind::Calc,
                icon: None,
                score: 1.0,
            });
        }
        items.extend(apps);

        // 追加翻译和搜索兜底（仅在查询非空且未命中计算时）
        if !calc_hit && !query.trim().is_empty() {
            // 本地翻译（translate_enable 控制）
            if translate_enable {
                if let Some(definitions) = &local_translation {
                    items.push(LauncherItem {
                        key: format!("translate:{}", query.trim()),
                        title: definitions.clone(),
                        subtitle: Some("本地词典".to_string()),
                        kind: LauncherKind::Translate,
                        icon: None,
                        score: 0.0,
                    });
                }
            }

            // 浏览器翻译（translate_web_enabled 控制）：整句交给 Google 翻译
            if web_translate {
                let target = match crate::services::translate::detect_language(&query) {
                    crate::services::translate::TranslateDirection::EnToZh => "翻译成中文",
                    crate::services::translate::TranslateDirection::ZhToEn => "翻译成英文",
                };
                items.push(LauncherItem {
                    key: format!("translate-web:{}", query.trim()),
                    title: "Google 翻译".to_string(),
                    subtitle: Some(format!("{} · 在浏览器中打开", target)),
                    kind: LauncherKind::TranslateWeb,
                    icon: None,
                    score: 0.0,
                });
            }

            // 搜索引擎（search_enable 控制）
            if search_enable {
                for (index, engine) in search_engines.iter().enumerate().take(MAX_SEARCH_ENGINES) {
                    items.push(LauncherItem {
                        key: format!("search:{}:{}", index, query.trim()),
                        title: engine.name.clone(),
                        subtitle: Some(format!("在 {} 中搜索", engine.name)),
                        kind: LauncherKind::Search,
                        icon: None,
                        score: 0.0,
                    });
                }
            }
        }

        Ok::<_, AppError>(LauncherQueryResult { items, hint: None })
    })
    .await
    .map_err(|error| AppError::Internal(format!("launcher query join failed: {}", error)))??;

    Ok(result)
}

/// 查询内置命令
fn query_builtin_commands(query: &str, limit: usize) -> Result<LauncherQueryResult, AppError> {
    use crate::models::{LauncherItem, LauncherKind};

    let cmd_part = query.trim().trim_start_matches('>').trim().to_lowercase();
    let mut items: Vec<LauncherItem> = BuiltinCommand::all()
        .iter()
        .filter(|cmd| {
            cmd_part.is_empty()
                || cmd.name().to_lowercase().contains(&cmd_part)
                || format!("> {}", cmd.name())
                    .to_lowercase()
                    .contains(&cmd_part)
        })
        .map(|cmd| LauncherItem {
            key: format!("cmd:{}", cmd.name()),
            title: cmd.name().to_string(),
            subtitle: Some(cmd.description().to_string()),
            kind: LauncherKind::Command,
            icon: None,
            score: 1.0,
        })
        .collect();

    items.truncate(limit);
    Ok(LauncherQueryResult { items, hint: None })
}

/// 启动并发去重（R-022）
///
/// 前端已有 launchingRef，但热键/托盘/多入口仍可能并发触发同一条目；
/// 同一 key 的启动流程进行中时忽略重复请求，避免重复起进程与重复计频率。
#[derive(Default)]
pub struct LaunchGuard(std::sync::Mutex<std::collections::HashSet<String>>);

impl LaunchGuard {
    /// 尝试占用 key；已被占用返回 false
    fn try_begin(&self, key: &str) -> bool {
        let mut set = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set.insert(key.to_string())
    }

    /// 释放 key（无论启动成功与否都要调用）
    fn finish(&self, key: &str) {
        let mut set = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set.remove(key);
    }
}

/// 启动前置校验：win32 目标必须存在；url 不做文件检查（R-021）
fn validate_launch_target(kind: &str, target: &str) -> Result<(), AppError> {
    if kind == "win32" && !std::path::Path::new(target).is_file() {
        return Err(AppError::LaunchFailed(
            "应用不存在或已被移动，请重建索引".to_string(),
        ));
    }
    Ok(())
}

/// 打开启动器选中的应用或执行内置命令
///
/// 顺序为「先启动、成功后再隐藏浮层」：启动失败时面板保持可见，可继续换一条重试。
#[tauri::command]
pub async fn launcher_execute(
    app: tauri::AppHandle,
    window: tauri::Window,
    key: String,
    keep_open: Option<bool>,
) -> Result<(), AppError> {
    let keep_open = keep_open.unwrap_or(false);

    // 处理浏览器翻译行（打开 Google 翻译）
    if key.starts_with("translate-web:") {
        return execute_web_translate(&app, &key).await;
    }

    // 处理翻译行（复制释义到剪贴板）
    if key.starts_with("translate:") {
        return execute_translate(&app, &key, keep_open).await;
    }

    // 处理搜索行（打开浏览器）
    if key.starts_with("search:") {
        return execute_search(&app, &key).await;
    }

    // 处理计算行（复制结果到剪贴板）
    if key.starts_with("calc:") {
        return execute_calc(&app, &key, keep_open).await;
    }

    let guard = app.state::<LaunchGuard>();
    if !guard.try_begin(&key) {
        log::debug!("launcher execute deduped (already launching): key={}", key);
        return Ok(());
    }
    let result = execute_launch(app.clone(), window, key.clone(), keep_open).await;
    guard.finish(&key);
    result
}

/// 执行浏览器翻译：按原文重新判方向，拼 Google 翻译 URL 并打开
///
/// 清空浮层交给失焦：浏览器接管前台后浮层自动隐藏，与搜索行一致。
async fn execute_web_translate(app: &tauri::AppHandle, key: &str) -> Result<(), AppError> {
    let query = key.strip_prefix("translate-web:").unwrap_or_default();
    let url = crate::services::translate::build_google_translate_url(query)
        .ok_or_else(|| AppError::LaunchFailed("无法生成翻译链接".to_string()))?;

    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(&url, None::<&str>)
        .map_err(|e| AppError::Internal(format!("打开浏览器失败：{}", e)))?;

    log::info!("web translate opened in browser: {}", url);
    Ok(())
}

/// 执行翻译：复制释义到剪贴板
async fn execute_translate(
    app: &tauri::AppHandle,
    key: &str,
    keep_open: bool,
) -> Result<(), AppError> {
    let query = key.trim_start_matches("translate:");

    // 重新查询词典获取完整释义
    if let Some(translate_service) = app.try_state::<crate::services::translate::TranslateService>()
    {
        if let Some(translation) = translate_service.translate(query) {
            let definitions = translation
                .phonetic
                .map(|p| format!("[{}] {}", p, translation.definitions))
                .unwrap_or(translation.definitions);

            // 写入剪贴板
            crate::platform::clipboard::write_clipboard_content(
                &crate::platform::clipboard::ClipboardContent::Text(definitions),
            )?;

            log::info!("translate copied to clipboard: {}", query);
        }
    }

    // 复制后焦点回到原窗口，便于直接粘贴
    if !keep_open {
        hide_overlay_after_copy(app);
    }

    Ok(())
}

/// 执行计算：重新求值后复制结果到剪贴板
///
/// 不信任前端传来的结果，`calc:` key 只带归一化表达式。
async fn execute_calc(app: &tauri::AppHandle, key: &str, keep_open: bool) -> Result<(), AppError> {
    let expression = key.strip_prefix("calc:").unwrap_or_default();
    let result = crate::services::calc::evaluate(expression)
        .ok_or_else(|| AppError::LaunchFailed("算式无法计算".to_string()))?;

    crate::platform::clipboard::write_clipboard_content(
        &crate::platform::clipboard::ClipboardContent::Text(result.value.clone()),
    )?;
    log::info!(
        "calc copied to clipboard: {} = {}",
        result.expression,
        result.value
    );

    // 复制后焦点回到原窗口，便于直接粘贴
    if !keep_open {
        hide_overlay_after_copy(app);
    }

    Ok(())
}

/// 复制类结果执行后收起浮层：恢复焦点到原窗口，便于直接粘贴。
fn hide_overlay_after_copy(app: &tauri::AppHandle) {
    if let Some(manager) = app.try_state::<OverlayManager>() {
        if let Some(webview) = app.get_webview_window("overlay") {
            if let Err(error) = manager.hide(&webview, HideReason::UserCommand) {
                log::warn!("hide overlay after copy failed: {}", error);
            }
        }
    }
}

/// 执行搜索：打开浏览器
async fn execute_search(app: &tauri::AppHandle, key: &str) -> Result<(), AppError> {
    // 解析 key：search:{index}:{query}
    let parts: Vec<&str> = key.splitn(3, ':').collect();
    if parts.len() != 3 {
        return Err(AppError::LaunchFailed("搜索 key 格式错误".to_string()));
    }

    let index: usize = parts[1]
        .parse()
        .map_err(|_| AppError::LaunchFailed("搜索引擎索引格式错误".to_string()))?;
    let query = parts[2];

    // 从设置缓存读取搜索引擎列表
    let db_path = app
        .try_state::<DbPath>()
        .map(|state| state.as_path().to_path_buf())
        .ok_or_else(|| AppError::Storage("数据库尚未就绪".to_string()))?;
    let settings_cache = app.state::<SettingsCache>().inner().clone();
    let settings =
        tauri::async_runtime::spawn_blocking(move || settings_cache.get_or_load(&db_path))
            .await
            .map_err(|error| AppError::Internal(format!("load settings join failed: {}", error)))?;

    let engine = settings
        .search_engines
        .get(index)
        .ok_or_else(|| AppError::LaunchFailed("搜索引擎不存在".to_string()))?;

    // 构造 URL
    let encoded = urlencoding::encode(query.trim());
    let url = engine.url_template.replace("{query}", &encoded);

    // 打开浏览器
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(&url, None::<&str>)
        .map_err(|e| AppError::Internal(format!("打开浏览器失败：{}", e)))?;

    log::info!("search opened in browser: {}", url);
    Ok(())
}

/// 启动编排主体（launcher_execute 的去重包装内调用）
async fn execute_launch(
    app: tauri::AppHandle,
    _window: tauri::Window,
    key: String,
    keep_open: bool,
) -> Result<(), AppError> {
    // 检查是否是内置命令（key 以 "cmd:" 开头）
    if key.starts_with("cmd:") {
        return execute_builtin_command(&app, &key, keep_open).await;
    }

    let db_path = app
        .try_state::<DbPath>()
        .map(|state| state.as_path().to_path_buf())
        .ok_or_else(|| AppError::Storage("数据库尚未就绪".to_string()))?;

    let lookup_key = key.clone();
    let row = tauri::async_runtime::spawn_blocking(move || {
        let storage = ClipboardStorage::open_readonly_at(&db_path)?;
        storage.load_app(&lookup_key)
    })
    .await
    .map_err(|error| AppError::Internal(format!("launcher execute join failed: {}", error)))??
    .ok_or_else(|| AppError::LaunchFailed("应用索引中没有该条目，请重建索引".to_string()))?;

    let launch_row = row.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // 目标文件已被移动/删除时提前给出明确原因，不惊动 ShellExecute（R-021）
        validate_launch_target(&launch_row.kind, &launch_row.target)?;
        // 浮层此时在前台，先授权新进程抢占前台
        crate::platform::apps::allow_foreground();
        match launch_row.kind.as_str() {
            "win32" | "url" => {
                crate::platform::apps::launch_win32(&launch_row.target, launch_row.args.as_deref())
            }
            "uwp" => crate::platform::apps::launch_uwp(&launch_row.target),
            "command" => Err(AppError::LaunchFailed(
                "内置命令不应从应用索引执行".to_string(),
            )),
            _ => Err(AppError::LaunchFailed("不支持的应用类型".to_string())),
        }
    })
    .await
    .map_err(|error| AppError::Internal(format!("launcher launch join failed: {}", error)))??;

    // 根据 keep_open 决定是否隐藏浮层
    if !keep_open {
        if let Some(manager) = app.try_state::<OverlayManager>() {
            if let Some(webview) = app.get_webview_window("overlay") {
                // 应用已经起来了，隐藏失败只影响观感，不应报成「打开失败」
                if let Err(error) = manager.hide(&webview, HideReason::Launch) {
                    log::warn!("hide overlay after launch failed: {}", error);
                }
            }
        }
    }

    // 使用频率记录失败不影响打开结果，只记日志
    let usage_key = row.key.clone();
    if let Some(path) = app
        .try_state::<DbPath>()
        .map(|state| state.as_path().to_path_buf())
    {
        let usage_cache = app.state::<LauncherCache>().inner().clone();
        tauri::async_runtime::spawn(async move {
            let result = tauri::async_runtime::spawn_blocking(move || -> Result<(), AppError> {
                let mut storage = ClipboardStorage::open_write_at(&path)?;
                let used_at = now_ms();
                storage.bump_usage(&usage_key, "app", used_at)?;
                usage_cache.record_usage(&usage_key, used_at);
                Ok(())
            })
            .await;
            match result {
                Ok(Err(error)) => log::warn!("bump usage failed: {}", error),
                Err(error) => log::warn!("bump usage join failed: {}", error),
                Ok(Ok(())) => {}
            }
        });
    }

    Ok(())
}

/// 执行内置命令
async fn execute_builtin_command(
    app: &tauri::AppHandle,
    key: &str,
    keep_open: bool,
) -> Result<(), AppError> {
    let cmd_name = key.trim_start_matches("cmd:");
    let cmd = BuiltinCommand::all()
        .iter()
        .find(|c| c.name() == cmd_name)
        .ok_or_else(|| AppError::LaunchFailed(format!("未知命令: {}", cmd_name)))?;

    log::info!("execute builtin command: {:?}", cmd);

    match cmd {
        BuiltinCommand::LockScreen => {
            tauri::async_runtime::spawn_blocking(crate::platform::system::lock_screen)
                .await
                .map_err(|e| AppError::Internal(format!("lock_screen join failed: {}", e)))??;
        }
        BuiltinCommand::Sleep => {
            tauri::async_runtime::spawn_blocking(crate::platform::system::sleep)
                .await
                .map_err(|e| AppError::Internal(format!("sleep join failed: {}", e)))??;
        }
        BuiltinCommand::OpenSettings => {
            // 设置窗口是懒创建的：没从托盘打开过时 get_webview_window 返回 None，
            // 直接复用托盘入口，保证首次执行也能创建并聚焦。
            crate::services::tray::show_settings(app)?;
        }
        BuiltinCommand::ClearClipboard => {
            let db_path = app
                .try_state::<DbPath>()
                .map(|state| state.as_path().to_path_buf())
                .ok_or_else(|| AppError::Storage("数据库尚未就绪".to_string()))?;
            tauri::async_runtime::spawn_blocking(move || {
                let mut storage = ClipboardStorage::open_write_at(&db_path)?;
                storage.clear_history(true)
            })
            .await
            .map_err(|e| AppError::Internal(format!("clear join failed: {}", e)))??;
        }
        BuiltinCommand::RebuildIndex => {
            let db_path = app
                .try_state::<DbPath>()
                .map(|state| state.as_path().to_path_buf())
                .ok_or_else(|| AppError::Storage("数据库尚未就绪".to_string()))?;
            let lock = app
                .try_state::<IndexRebuildLock>()
                .map(|state| state.inner().clone())
                .unwrap_or_default();
            let cache = app.state::<LauncherCache>().inner().clone();
            tauri::async_runtime::spawn_blocking(move || -> Result<(), AppError> {
                rebuild_index(&db_path, &lock)?;
                if let Err(error) = cache.reload(&db_path) {
                    log::warn!("launcher cache reload after rebuild failed: {}", error);
                }
                Ok(())
            })
            .await
            .map_err(|e| AppError::Internal(format!("rebuild join failed: {}", e)))??;
        }
        BuiltinCommand::Quit => {
            app.exit(0);
        }
    }

    // 根据 keep_open 决定是否隐藏浮层
    if !keep_open {
        if let Some(window) = app.get_webview_window("overlay") {
            if let Err(error) = window.hide() {
                log::warn!("hide overlay after command failed: {}", error);
            }
        }
    }

    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{compute_apps_cap, validate_launch_target, web_translate_visible, LaunchGuard};

    #[test]
    #[allow(non_snake_case)]
    fn 应用配额给工具行留位且至少保留三个() {
        // 计算 / 本地翻译 / 搜索各占 1 条（搜索最多 3）
        assert_eq!(compute_apps_cap(0), 10);
        assert_eq!(compute_apps_cap(1), 9);
        assert_eq!(compute_apps_cap(3), 7);
        // 预算被占满时兜底 3 个应用
        assert_eq!(compute_apps_cap(7), 3);
        assert_eq!(compute_apps_cap(12), 3);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 浏览器翻译行只在句子且本地未命中时出现() {
        // 整句 + 本地未命中 → 出现
        assert!(web_translate_visible(true, false, false, "how are you"));
        assert!(web_translate_visible(true, false, false, "今天天气怎么样"));
        // 本地词典命中：已有本地翻译行，不重复
        assert!(!web_translate_visible(true, false, true, "how are you"));
        // 单词 / 中文词：不当作句子
        assert!(!web_translate_visible(true, false, false, "chrome"));
        assert!(!web_translate_visible(true, false, false, "你好"));
        // 命中计算：计算行独占
        assert!(!web_translate_visible(true, true, false, "1+2"));
        // 开关关闭 / 空输入 / 超长输入
        assert!(!web_translate_visible(false, false, false, "how are you"));
        assert!(!web_translate_visible(true, false, false, "   "));
        let long = "word ".repeat(80); // 400 字符
        assert!(!web_translate_visible(true, false, false, &long));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 并发启动去重只接受首个请求() {
        let guard = LaunchGuard::default();
        assert!(guard.try_begin("chrome.exe"));
        assert!(
            !guard.try_begin("chrome.exe"),
            "启动中重复请求应被忽略（R-022）"
        );
        assert!(guard.try_begin("notepad.exe"), "不同条目互不影响");
        guard.finish("chrome.exe");
        assert!(guard.try_begin("chrome.exe"), "完成后应允许再次启动");
    }

    #[test]
    #[allow(non_snake_case)]
    fn 启动前置校验区分类型() {
        let exe = std::env::current_exe()
            .expect("定位测试可执行文件")
            .to_string_lossy()
            .to_string();
        assert!(validate_launch_target("win32", &exe).is_ok());
        assert!(
            validate_launch_target("win32", r"C:\quick-not-exist\missing.exe").is_err(),
            "失效 win32 目标应提前拒绝（R-021）"
        );
        // url 不做文件存在性检查
        assert!(validate_launch_target("url", "https://example.com").is_ok());
    }
}
