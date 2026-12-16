// 设置内存缓存
//
// 热键路径上的查询（启动器 / 转换 / 设置页 / 失焦策略）不应每次打开 SQLite。
// 启动时由 `lib.rs::setup` 写入一次，`settings_update` 写库成功后同步更新。

use crate::models::Settings;
use crate::services::hotkey::HotkeyAction;
use crate::services::storage::ClipboardStorage;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct SettingsCache {
    inner: Arc<Mutex<Option<Settings>>>,
}

impl SettingsCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// 仅测试/启动初始化使用：直接写入缓存值
    #[cfg(test)]
    pub fn with(settings: Settings) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Some(settings))),
        }
    }

    /// 更新缓存；写入设置成功后调用
    pub fn set(&self, settings: Settings) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(settings);
        }
    }

    /// 读取缓存；首次调用时从数据库加载并回填
    pub fn get_or_load(&self, db_path: &Path) -> Settings {
        if let Some(settings) = self.inner.lock().ok().and_then(|guard| guard.clone()) {
            return settings;
        }

        let loaded = match ClipboardStorage::open_readonly_at(db_path) {
            Ok(storage) => storage.load_settings(),
            Err(error) => {
                log::warn!("settings cache load failed: {}", error);
                Settings::default()
            }
        };

        let mut guard = match self.inner.lock() {
            Ok(guard) => guard,
            Err(_) => return loaded,
        };
        if let Some(existing) = guard.as_ref() {
            return existing.clone();
        }
        *guard = Some(loaded.clone());
        loaded
    }

    /// 热键改绑成功后的后台持久化：同步更新缓存中的热键字段
    pub fn update_hotkey(&self, action: &str, accelerator: &str) {
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        let Some(settings) = guard.as_mut() else {
            return;
        };
        match HotkeyAction::from_str(action) {
            Some(HotkeyAction::Launcher) => settings.launcher_hotkey = accelerator.to_string(),
            Some(HotkeyAction::Clipboard) => settings.clipboard_hotkey = accelerator.to_string(),
            Some(HotkeyAction::Convert) => settings.convert_hotkey = accelerator.to_string(),
            Some(HotkeyAction::Screenshot) => settings.screenshot_hotkey = accelerator.to_string(),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(non_snake_case)]
    fn 写入后的设置直接从缓存读取() {
        let cache = SettingsCache::new();
        let settings = Settings {
            theme: "dark".to_string(),
            ..Settings::default()
        };
        cache.set(settings.clone());

        let loaded = cache.get_or_load(Path::new("does-not-exist/quick.db"));
        assert_eq!(loaded.theme, "dark");
        assert_eq!(loaded.launcher_hotkey, settings.launcher_hotkey);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 热键改绑同步更新缓存字段() {
        let cache = SettingsCache::with(Settings::default());
        cache.update_hotkey("launcher", "Ctrl+Shift+K");

        let loaded = cache.get_or_load(Path::new("does-not-exist/quick.db"));
        assert_eq!(loaded.launcher_hotkey, "Ctrl+Shift+K");
        assert_eq!(
            loaded.clipboard_hotkey,
            Settings::default().clipboard_hotkey
        );
    }
}
