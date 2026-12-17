// 转换会话的 UI 缓存
//
// 热键回调读不到 WebView 里的「当前高亮值」：由前端在选中变化时上报。
// 最近一次查询输入由 `convert_query` 顺带写入，用于「没有选中项时保留输入重开」。

use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
pub struct ConvertSession {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    last_query: Option<String>,
    selected_value: Option<String>,
}

impl ConvertSession {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// `convert_query` 每次查询时记录输入
    pub fn set_query(&self, query: &str) {
        self.lock().last_query = Some(query.to_string());
    }

    /// 前端上报当前高亮结果（空列表时为 None）
    pub fn set_selection(&self, value: Option<String>) {
        self.lock().selected_value = value;
    }

    /// 重启转换时的预填：优先高亮结果，其次最近输入
    pub fn restart_prefill(&self) -> Option<String> {
        let inner = self.lock();
        inner
            .selected_value
            .clone()
            .or_else(|| inner.last_query.clone())
    }

    /// 转换面板关闭 / 切换到其他模式时清空，避免链式转换拿到旧值
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.last_query = None;
        inner.selected_value = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(non_snake_case)]
    fn 重启优先使用高亮值() {
        let session = ConvertSession::new();
        session.set_query("1700000000");
        session.set_selection(Some("2023-11-15 06:13:20".into()));
        assert_eq!(
            session.restart_prefill().as_deref(),
            Some("2023-11-15 06:13:20")
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 没有高亮值时沿用最近输入() {
        let session = ConvertSession::new();
        session.set_query("hello");
        session.set_selection(None);
        assert_eq!(session.restart_prefill().as_deref(), Some("hello"));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 清空后没有预填() {
        let session = ConvertSession::new();
        session.set_query("hello");
        session.set_selection(Some("x".into()));
        session.clear();
        assert_eq!(session.restart_prefill(), None);
    }
}
