// 启动器查询快照缓存
//
// 启动器每次打开都加载整张应用索引和全部使用统计会反复制造 SQLite I/O。
// 这里缓存只读快照：索引重建后整体 reload，每次启动应用后原地更新 usage。
// 设置单独由 `SettingsCache` 持有，避免两处状态不一致。

use crate::error::AppError;
use crate::services::storage::{AppIndexRow, ClipboardStorage, UsageStat};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, Clone)]
pub struct LauncherSnapshot {
    pub rows: Arc<Vec<AppIndexRow>>,
    pub usage: Arc<HashMap<String, UsageStat>>,
}

#[derive(Clone, Default)]
pub struct LauncherCache {
    inner: Arc<Mutex<Option<Arc<LauncherSnapshot>>>>,
}

impl LauncherCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> Result<MutexGuard<'_, Option<Arc<LauncherSnapshot>>>, AppError> {
        self.inner
            .lock()
            .map_err(|_| AppError::Internal("launcher cache lock poisoned".into()))
    }

    fn peek(&self) -> Option<Arc<LauncherSnapshot>> {
        self.inner.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn load_from_db(db_path: &Path) -> Result<Arc<LauncherSnapshot>, AppError> {
        let storage = ClipboardStorage::open_readonly_at(db_path)?;
        let rows = storage.load_app_index()?;
        let usage = storage
            .load_usage_stats()?
            .into_iter()
            .map(|stat| (stat.key.clone(), stat))
            .collect();
        Ok(Arc::new(LauncherSnapshot {
            rows: Arc::new(rows),
            usage: Arc::new(usage),
        }))
    }

    /// 取当前快照；首次调用从数据库加载并回填缓存
    pub fn snapshot(&self, db_path: &Path) -> Result<Arc<LauncherSnapshot>, AppError> {
        if let Some(snapshot) = self.peek() {
            return Ok(snapshot);
        }

        let loaded = Self::load_from_db(db_path)?;
        let mut guard = self.lock()?;
        if let Some(existing) = guard.as_ref() {
            return Ok(Arc::clone(existing));
        }
        *guard = Some(Arc::clone(&loaded));
        log::info!("launcher cache loaded: rows={}", loaded.rows.len());
        Ok(loaded)
    }

    /// 索引变化后整体替换缓存
    pub fn reload(&self, db_path: &Path) -> Result<(), AppError> {
        let snapshot = Self::load_from_db(db_path)?;
        let row_count = snapshot.rows.len();
        *self.lock()? = Some(snapshot);
        log::info!("launcher cache reloaded: rows={}", row_count);
        Ok(())
    }

    /// 启动应用成功后同步刷新使用频率，避免下一次查询仍用旧分数
    pub fn record_usage(&self, key: &str, now_ms: i64) {
        let Ok(mut guard) = self.lock() else {
            return;
        };
        let Some(current) = guard.as_ref() else {
            return;
        };
        let mut usage = (*current.usage).clone();
        let entry = usage.entry(key.to_string()).or_insert_with(|| UsageStat {
            key: key.to_string(),
            kind: "app".to_string(),
            use_count: 0,
            last_used_at: 0,
        });
        entry.use_count += 1;
        entry.last_used_at = now_ms;
        *guard = Some(Arc::new(LauncherSnapshot {
            rows: Arc::clone(&current.rows),
            usage: Arc::new(usage),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::storage::AppIndexRow;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db(tag: &str) -> PathBuf {
        let unique = format!(
            "quick-launcher-cache-{}-{}-{}",
            tag,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        );
        std::env::temp_dir().join(unique).join("quick.db")
    }

    fn row(key: &str, name: &str) -> AppIndexRow {
        AppIndexRow {
            key: key.to_string(),
            name: name.to_string(),
            target: key.to_string(),
            args: None,
            kind: "win32".to_string(),
            source: "start_menu".to_string(),
            icon_path: None,
            aliases: Vec::new(),
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn 快照缓存命中后不重复读库且reload能刷新() {
        let db_path = temp_db("snapshot");
        let mut storage = ClipboardStorage::open_at(&db_path).expect("open db");
        storage
            .replace_app_index(&[row("a.exe", "Alpha")], 1000)
            .expect("replace index");
        storage
            .bump_usage("a.exe", "app", 2000)
            .expect("bump usage");
        drop(storage);

        let cache = LauncherCache::new();
        let first = cache.snapshot(&db_path).expect("first snapshot");
        assert_eq!(first.rows.len(), 1);
        assert_eq!(first.usage["a.exe"].use_count, 1);

        // 直接改库：缓存命中时仍返回旧快照
        let mut storage = ClipboardStorage::open_write_at(&db_path).expect("open write db");
        storage
            .replace_app_index(&[row("a.exe", "Alpha"), row("b.exe", "Beta")], 3000)
            .expect("replace index");
        drop(storage);

        let cached = cache.snapshot(&db_path).expect("cached snapshot");
        assert_eq!(cached.rows.len(), 1);

        cache.reload(&db_path).expect("reload");
        let reloaded = cache.snapshot(&db_path).expect("reloaded snapshot");
        assert_eq!(reloaded.rows.len(), 2);

        if let Some(dir) = db_path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn 记录使用次数原地更新缓存() {
        let db_path = temp_db("usage");
        let mut storage = ClipboardStorage::open_at(&db_path).expect("open db");
        storage
            .replace_app_index(&[row("a.exe", "Alpha")], 1000)
            .expect("replace index");
        drop(storage);

        let cache = LauncherCache::new();
        let before = cache.snapshot(&db_path).expect("snapshot");
        assert!(before.usage.get("a.exe").is_none());

        cache.record_usage("a.exe", 5000);
        let after = cache.snapshot(&db_path).expect("snapshot");
        let stat = after.usage.get("a.exe").expect("usage recorded");
        assert_eq!(stat.use_count, 1);
        assert_eq!(stat.last_used_at, 5000);

        if let Some(dir) = db_path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
