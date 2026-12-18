use crate::command_macros::{validate_custom_commands, CustomCommand};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClipKind {
    #[serde(rename = "text")]
    Text,
    #[serde(rename = "html")]
    Html,
    #[serde(rename = "rtf")]
    Rtf,
    #[serde(rename = "image")]
    Image,
    #[serde(rename = "files")]
    Files,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardItem {
    pub id: i64,
    pub kind: ClipKind,
    pub preview: String,
    pub created_at: i64,
    pub last_copied_at: i64,
    pub copy_count: i64,
    pub pinned: bool,
    pub sensitive: bool, // 未使用（敏感内容过滤功能已移除）
    pub truncated: bool,
    pub byte_size: i64,
    pub thumb_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum LauncherKind {
    #[serde(rename = "app")]
    App,
    #[serde(rename = "file")]
    File,
    #[serde(rename = "command")]
    Command,
    #[serde(rename = "translate")]
    Translate,
    /// 浏览器翻译（整句）：打开 Google 翻译，不复制、不出内联译文
    #[serde(rename = "translate-web")]
    TranslateWeb,
    #[serde(rename = "search")]
    Search,
    #[serde(rename = "calc")]
    Calc,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherItem {
    pub key: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub kind: LauncherKind,
    pub icon: Option<String>,
    pub score: f32,
}

/// 应用索引重建结果（`app_index_rebuild` 返回）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppIndexRebuildResult {
    /// 写入的应用条数
    pub count: usize,
}

/// 启动器查询结果（`launcher_query` 返回）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherQueryResult {
    /// 最多 12 条，已按得分排序
    pub items: Vec<LauncherItem>,
    /// 可选提示（如前缀补全建议）
    pub hint: Option<String>,
}

/// 显示器或窗口的矩形，物理像素
///
/// 截图 payload 里是**显示器内相对坐标**（左上角为 0,0）；平台层返回屏幕绝对坐标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// 屏幕坐标点（物理像素）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

/// 截图窗口拉取的图像数据（`screenshot_payload` 返回）
///
/// 宽高是**物理像素**；前端用实际渲染尺寸换算裁剪，不依赖后端缩放。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenshotPayload {
    pub shot_id: u64,
    pub png_base64: String,
    pub width: u32,
    pub height: u32,
    /// 截图时刻显示器内的顶层窗口矩形（相对显示器左上角，最上层在前）
    pub windows: Vec<ScreenRect>,
    /// 截图时刻光标位置（相对显示器左上角），用于首帧高亮
    pub cursor: Option<ScreenPoint>,
}

/// 贴图窗口拉取的图像数据（`pin_payload` 返回）
///
/// 贴图窗口尺寸已由后端按物理像素设置，前端只需铺满窗口。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinPayload {
    pub pin_id: u64,
    pub png_base64: String,
    pub width: u32,
    pub height: u32,
}

/// 设置（存 settings 表，单条 JSON；v2 migration）
///
/// 所有字段带 serde 默认值，旧版本 JSON 缺字段时自动补默认。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    /// 启动器热键
    #[serde(default = "default_launcher_hotkey")]
    pub launcher_hotkey: String,
    /// 剪贴板热键
    #[serde(default = "default_clipboard_hotkey")]
    pub clipboard_hotkey: String,
    /// 保留天数：7 / 15 / 30 / 90，-1 表示永不
    #[serde(default = "default_retention_days")]
    pub retention_days: i32,
    /// 条数上限：1000–50000
    #[serde(default = "default_max_items")]
    pub max_items: i32,
    /// blob 总预算（MB）：100–2000
    #[serde(default = "default_blob_budget_mb")]
    pub blob_budget_mb: i32,
    /// 是否记录文本（含富文本）
    #[serde(default = "default_true")]
    pub record_text: bool,
    /// 是否记录图片
    #[serde(default = "default_true")]
    pub record_image: bool,
    /// 是否记录文件列表
    #[serde(default = "default_true")]
    pub record_files: bool,
    /// 排除应用（进程名列表，通配匹配在 T-207 实现）
    #[serde(default = "default_excluded_apps")]
    pub excluded_apps: Vec<String>,
    /// 主题：system / light / dark
    #[serde(default = "default_theme")]
    pub theme: String,
    /// 开机自启
    #[serde(default)]
    pub autostart: bool,
    /// 暂停记录（持久化；托盘「暂停直到重启」不写该项）
    #[serde(default)]
    pub pause_recording: bool,
    /// 粘贴后还原原剪贴板（T-205 开关，默认关）
    #[serde(default)]
    pub restore_clipboard_after_paste: bool,
    /// 快速转换热键
    #[serde(default = "default_convert_hotkey")]
    pub convert_hotkey: String,
    /// 截图热键
    #[serde(default = "default_screenshot_hotkey")]
    pub screenshot_hotkey: String,
    /// 时间转换器开关
    #[serde(default = "default_true")]
    pub convert_time_enabled: bool,
    /// MD5 转换器开关
    #[serde(default = "default_true")]
    pub convert_md5_enabled: bool,
    /// JSON 格式化开关
    #[serde(default = "default_true")]
    pub convert_json_enabled: bool,
    /// 时区列表（UTC 偏移，如 "+8"、"+5:30"）
    /// 顺序 = 输出顺序
    #[serde(default = "default_convert_timezones")]
    pub convert_timezones: Vec<String>,
    /// 计算器开关（默认开启）
    #[serde(default = "default_true")]
    pub calc_enabled: bool,
    /// 翻译与搜索兜底开关（默认开启）
    #[serde(default = "default_true")]
    pub translate_enabled: bool,
    /// 浏览器翻译（整句，Google 翻译）开关，默认开启
    #[serde(default = "default_true")]
    pub translate_web_enabled: bool,
    /// 搜索兜底开关（默认开启）
    #[serde(default = "default_true")]
    pub search_enabled: bool,
    /// 应用搜索条数（3–10，默认 5）
    #[serde(default = "default_launcher_app_limit")]
    pub launcher_app_limit: u32,
    /// 搜索引擎列表（最多 3 条）
    #[serde(default = "default_search_engines")]
    pub search_engines: Vec<SearchEngine>,
    /// 划词读取 UIA 失败后用 Ctrl+C 回退（默认开；副作用见 convert 设计文档 §4.4）
    #[serde(default = "default_true")]
    pub selection_copy_fallback: bool,
    /// JSON 详情窗口失焦时自动关闭（默认开）
    #[serde(default = "default_true")]
    pub json_detail_close_on_blur: bool,
    /// 终端命令宏（名称 + sh 模板），由 quick-cli 在终端中执行
    #[serde(default)]
    pub custom_commands: Vec<CustomCommand>,
}

/// 搜索引擎配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchEngine {
    /// 显示名称
    pub name: String,
    /// URL 模板，含 {query} 占位符
    pub url_template: String,
}

/// 应用搜索条数默认值
fn default_launcher_app_limit() -> u32 {
    5
}

/// 默认搜索引擎列表
fn default_search_engines() -> Vec<SearchEngine> {
    vec![
        SearchEngine {
            name: "Google".to_string(),
            url_template: "https://www.google.com/search?q={query}".to_string(),
        },
        SearchEngine {
            name: "百度".to_string(),
            url_template: "https://www.baidu.com/s?wd={query}".to_string(),
        },
    ]
}

/// 启动器热键默认值
fn default_launcher_hotkey() -> String {
    "Alt+Space".to_string()
}
/// 剪贴板热键默认值
fn default_clipboard_hotkey() -> String {
    "Alt+V".to_string()
}
/// 保留天数默认 15 天
fn default_retention_days() -> i32 {
    15
}
/// 条数上限默认 10000
fn default_max_items() -> i32 {
    10_000
}
/// blob 预算默认 500MB
fn default_blob_budget_mb() -> i32 {
    500
}
/// 开关默认开
fn default_true() -> bool {
    true
}
/// 默认主题
fn default_theme() -> String {
    "system".to_string()
}
/// 默认空排除列表
fn default_excluded_apps() -> Vec<String> {
    Vec::new()
}
/// 转换热键默认值
fn default_convert_hotkey() -> String {
    "Alt+Q".to_string()
}
/// 截图热键默认值
fn default_screenshot_hotkey() -> String {
    "Alt+A".to_string()
}
/// 默认时区列表
fn default_convert_timezones() -> Vec<String> {
    vec!["+8".to_string(), "0".to_string()] // UTC +8, UTC +0
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            launcher_hotkey: default_launcher_hotkey(),
            clipboard_hotkey: default_clipboard_hotkey(),
            retention_days: default_retention_days(),
            max_items: default_max_items(),
            blob_budget_mb: default_blob_budget_mb(),
            record_text: true,
            record_image: true,
            record_files: true,
            excluded_apps: default_excluded_apps(),
            theme: default_theme(),
            autostart: false,
            pause_recording: false,
            restore_clipboard_after_paste: false,
            convert_hotkey: default_convert_hotkey(),
            screenshot_hotkey: default_screenshot_hotkey(),
            convert_time_enabled: true,
            convert_md5_enabled: true,
            convert_json_enabled: true,
            convert_timezones: default_convert_timezones(),
            calc_enabled: true,
            translate_enabled: true,
            translate_web_enabled: true,
            search_enabled: true,
            launcher_app_limit: default_launcher_app_limit(),
            search_engines: default_search_engines(),
            selection_copy_fallback: true,
            json_detail_close_on_blur: true,
            custom_commands: Vec::new(),
        }
    }
}

impl Settings {
    /// 合法的保留天数（-1 = 永不）
    pub const VALID_RETENTION_DAYS: [i32; 5] = [7, 15, 30, 90, -1];
    /// 条数上限范围
    pub const MIN_ITEMS: i32 = 1000;
    pub const MAX_ITEMS_LIMIT: i32 = 50000;
    /// blob 预算范围（MB）
    pub const MIN_BLOB_BUDGET_MB: i32 = 100;
    pub const MAX_BLOB_BUDGET_MB: i32 = 2000;

    /// 校验全部字段；错误信息为中文，用于 command 层拒绝非法 patch
    pub fn validate(&self) -> Result<(), String> {
        let hotkeys = [
            ("启动器热键", &self.launcher_hotkey),
            ("剪贴板热键", &self.clipboard_hotkey),
            ("转换热键", &self.convert_hotkey),
            ("截图热键", &self.screenshot_hotkey),
        ];
        for (name, accelerator) in hotkeys {
            validate_hotkey(accelerator).map_err(|reason| format!("{}：{}", name, reason))?;
        }

        // 全局热键不能相同，否则必然注册冲突
        for i in 0..hotkeys.len() {
            for j in (i + 1)..hotkeys.len() {
                if hotkeys[i].1 == hotkeys[j].1 {
                    return Err(format!("{}与{}不能相同", hotkeys[i].0, hotkeys[j].0));
                }
            }
        }

        if !Self::VALID_RETENTION_DAYS.contains(&self.retention_days) {
            return Err("保留天数只支持 7 / 15 / 30 / 90 天或永不".to_string());
        }

        if !(Self::MIN_ITEMS..=Self::MAX_ITEMS_LIMIT).contains(&self.max_items) {
            return Err(format!(
                "条数上限需在 {} 到 {} 之间",
                Self::MIN_ITEMS,
                Self::MAX_ITEMS_LIMIT
            ));
        }

        if !(Self::MIN_BLOB_BUDGET_MB..=Self::MAX_BLOB_BUDGET_MB).contains(&self.blob_budget_mb) {
            return Err(format!(
                "blob 预算需在 {} 到 {} MB 之间",
                Self::MIN_BLOB_BUDGET_MB,
                Self::MAX_BLOB_BUDGET_MB
            ));
        }

        if !["system", "light", "dark"].contains(&self.theme.as_str()) {
            return Err("主题只支持 system / light / dark".to_string());
        }

        for app_name in &self.excluded_apps {
            let trimmed = app_name.trim();
            if trimmed.is_empty() || trimmed.len() != app_name.len() {
                return Err("排除应用名称不能为空或含首尾空格".to_string());
            }
            if app_name.len() > 260 {
                return Err("排除应用名称过长".to_string());
            }
        }

        // 校验时区格式
        for tz in &self.convert_timezones {
            parse_offset_seconds(tz).map_err(|e| format!("时区 {} 格式错误：{}", tz, e))?;
        }

        if self.convert_timezones.is_empty() {
            return Err("时区列表不能为空".to_string());
        }

        // 校验应用搜索条数
        if !(3..=10).contains(&self.launcher_app_limit) {
            return Err("应用搜索条数需在 3 到 10 之间".to_string());
        }

        // 校验搜索引擎列表
        if self.search_engines.len() > 3 {
            return Err("搜索引擎最多 3 条".to_string());
        }
        for engine in &self.search_engines {
            if engine.name.trim().is_empty() {
                return Err("搜索引擎名称不能为空".to_string());
            }
            if engine.name.len() > 20 {
                return Err("搜索引擎名称过长".to_string());
            }
            if !engine.url_template.contains("{query}") {
                return Err("搜索引擎 URL 模板必须含 {query} 占位符".to_string());
            }
            if !engine.url_template.starts_with("https://") {
                return Err("搜索引擎 URL 必须以 https:// 开头".to_string());
            }
        }

        validate_custom_commands(&self.custom_commands)?;

        Ok(())
    }
}

/// 解析时区偏移（如 "+8" → 8小时, "+5:30" → 5小时30分钟）
///
/// 返回秒数，支持负数
pub fn parse_offset_seconds(tz: &str) -> Result<i32, String> {
    let trimmed = tz.trim();
    if trimmed.is_empty() {
        return Err("时区不能为空".to_string());
    }

    // 解析符号
    let (sign, rest) = if let Some(stripped) = trimmed.strip_prefix('+') {
        (1, stripped)
    } else if let Some(stripped) = trimmed.strip_prefix('-') {
        (-1, stripped)
    } else {
        (1, trimmed)
    };

    // 解析小时:分钟
    if let Some((h, m)) = rest.split_once(':') {
        let hours: i32 = h.parse().map_err(|_| "小时格式错误".to_string())?;
        let minutes: i32 = m.parse().map_err(|_| "分钟格式错误".to_string())?;

        // 校验范围
        if hours > 14 || minutes >= 60 {
            return Err("时区偏移超出范围".to_string());
        }

        Ok(sign * (hours * 3600 + minutes * 60))
    } else {
        let hours: i32 = rest.parse().map_err(|_| "小时格式错误".to_string())?;

        if hours > 14 {
            return Err("时区偏移超出范围".to_string());
        }

        Ok(sign * hours * 3600)
    }
}

/// 热键格式校验：必须为「修饰键+主键」形式，每段非空
///
/// 只校验格式，不检测是否被占用（占用属 T-103 运行时行为）。
fn validate_hotkey(accelerator: &str) -> Result<(), String> {
    let trimmed = accelerator.trim();
    if trimmed.is_empty() {
        return Err("不能为空".to_string());
    }

    let parts: Vec<&str> = trimmed.split('+').map(str::trim).collect();
    if parts.iter().any(|part| part.is_empty()) {
        return Err("格式错误，示例：Alt+Space".to_string());
    }
    if parts.len() < 2 {
        return Err("至少需要一个修饰键，示例：Alt+Space".to_string());
    }

    // 最后一段必须是真正的主键，不能还是修饰键
    //
    // 防止把「Ctrl+Super」这种只有修饰键的残缺组合存进数据库：
    // 它注册时必然解析失败，且会让启动流程反复回退默认键。
    let Some(main_key) = parts.last() else {
        return Err("格式错误，示例：Alt+Space".to_string());
    };
    const MODIFIER_NAMES: [&str; 11] = [
        "ctrl", "control", "alt", "option", "shift", "super", "meta", "win", "os", "hyper", "cmd",
    ];
    if MODIFIER_NAMES.contains(&main_key.to_ascii_lowercase().as_str()) {
        return Err("缺少主键，示例：Alt+Space（不能只用修饰键组合）".to_string());
    }

    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
}

/// 剪贴板列表筛选（与 UI 的 chip 一一对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClipFilter {
    #[default]
    All,
    Text,
    Image,
    Files,
    Favorites,
}

/// 激活方式：粘贴（Enter）或仅复制（Ctrl+Enter）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PasteMode {
    Paste,
    Copy,
}

/// `clipboard_list` 返回结构
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardListResult {
    pub items: Vec<ClipboardItem>,
    pub total: i64,
}

/// `clipboard_get` 返回结构（详情比列表多正文与 blob 绝对路径）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardDetail {
    pub id: i64,
    pub kind: ClipKind,
    pub preview: String,
    pub text_body: Option<String>,
    pub html: Option<String>,
    pub rtf: Option<String>,
    pub file_list: Option<Vec<String>>,
    /// 与 `file_list` 一一对应；文件仍存在为 true（缺失项在预览区标红）
    pub file_exists: Option<Vec<bool>>,
    /// 图片 blob 的绝对路径（前端用 `convertFileSrc` 转换）
    pub blob_path: Option<String>,
    pub thumb_path: Option<String>,
    pub byte_size: i64,
    pub created_at: i64,
    pub last_copied_at: i64,
    pub copy_count: i64,
    pub pinned: bool,
    pub truncated: bool,
}

/// 转换结果项
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConvertItem {
    /// 标签（如 "UTC +8"、"MD5"、"JSON"）
    pub label: String,
    /// 值（截断显示，复制完整值）
    pub value: String,
    /// 组类型（用于排序）
    pub group: ConvertGroup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConvertGroup {
    Time,
    Md5,
    Json,
}

/// convert_query 返回
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConvertQueryResult {
    pub items: Vec<ConvertItem>,
}

#[cfg(test)]
mod settings_tests {
    use super::*;

    #[test]
    #[allow(non_snake_case)]
    fn 默认设置校验通过() {
        assert!(Settings::default().validate().is_ok());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 非法保留天数被拒绝() {
        let first = Settings {
            retention_days: 16,
            ..Settings::default()
        };
        assert!(first.validate().is_err());

        let second = Settings {
            retention_days: -2,
            ..Settings::default()
        };
        assert!(second.validate().is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 条数上限越界被拒绝() {
        let low = Settings {
            max_items: 999,
            ..Settings::default()
        };
        assert!(low.validate().is_err());

        let high = Settings {
            max_items: 50_001,
            ..Settings::default()
        };
        assert!(high.validate().is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn blob预算越界被拒绝() {
        let low = Settings {
            blob_budget_mb: 99,
            ..Settings::default()
        };
        assert!(low.validate().is_err());

        let high = Settings {
            blob_budget_mb: 2001,
            ..Settings::default()
        };
        assert!(high.validate().is_err());

        assert!(Settings {
            blob_budget_mb: 100,
            ..Settings::default()
        }
        .validate()
        .is_ok());
        assert!(Settings {
            blob_budget_mb: 2000,
            ..Settings::default()
        }
        .validate()
        .is_ok());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 热键格式错误被拒绝() {
        assert!(Settings {
            launcher_hotkey: String::new(),
            ..Settings::default()
        }
        .validate()
        .is_err());
        assert!(Settings {
            launcher_hotkey: "Space".to_string(),
            ..Settings::default()
        }
        .validate()
        .is_err());
        assert!(Settings {
            launcher_hotkey: "Alt++Space".to_string(),
            ..Settings::default()
        }
        .validate()
        .is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 只有修饰键的热键被拒绝() {
        // 回归：录制器曾把 Win 键当成主键，产生「Ctrl+Super」缺主键的组合，
        // 注册必然失败且会被持久化，启动时反复回退。必须在校验层拦住。
        for bad in ["Ctrl+Super", "Ctrl+Shift", "Alt+Meta", "Shift+Win"] {
            assert!(
                Settings {
                    launcher_hotkey: bad.to_string(),
                    ..Settings::default()
                }
                .validate()
                .is_err(),
                "{bad} 应被拒绝"
            );
        }
        // 正常组合仍然通过
        for good in ["Super+Space", "Alt+Space", "Ctrl+Alt+K"] {
            let settings = Settings {
                launcher_hotkey: good.to_string(),
                ..Settings::default()
            };
            assert!(settings.validate().is_ok(), "{good} 应通过");
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn 主题非法被拒绝() {
        assert!(Settings {
            theme: "purple".to_string(),
            ..Settings::default()
        }
        .validate()
        .is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 排除应用空值被拒绝() {
        assert!(Settings {
            excluded_apps: vec![" KeePassXC.exe".to_string()],
            ..Settings::default()
        }
        .validate()
        .is_err());
        assert!(Settings {
            excluded_apps: vec![String::new()],
            ..Settings::default()
        }
        .validate()
        .is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 旧JSON缺字段时补默认() {
        let json = r#"{"launcher_hotkey":"Alt+Space"}"#;
        let settings: Settings = serde_json::from_str(json).expect("parse partial json");
        assert_eq!(settings.max_items, 10_000);
        assert!(settings.record_image);
        assert!(!settings.restore_clipboard_after_paste);
        // 划词 Ctrl+C 回退：新增字段对旧 JSON 补默认开
        assert!(settings.selection_copy_fallback);
        assert!(settings.custom_commands.is_empty());
        assert!(settings.validate().is_ok());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 非法终端命令让设置校验失败() {
        let settings = Settings {
            custom_commands: vec![crate::command_macros::CustomCommand {
                name: "g/c".to_string(),
                template: "echo hi".to_string(),
            }],
            ..Settings::default()
        };
        assert!(settings.validate().is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 旧JSON含已删除字段时被忽略() {
        // 旧版本设置里存在 actions_hotkey（划词热键），升级后不应导致读取失败
        let json = r#"{"launcher_hotkey":"Alt+Space","clipboard_hotkey":"Alt+V","actions_hotkey":"Alt+X"}"#;
        let settings: Settings = serde_json::from_str(json).expect("parse legacy json");
        assert_eq!(settings.clipboard_hotkey, "Alt+V");
        assert!(settings.validate().is_ok());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 设置保存读取往返() {
        let storage = crate::services::storage::ClipboardStorage::open_in_memory()
            .expect("open in-memory storage");
        let settings = Settings {
            max_items: 2000,
            excluded_apps: vec!["KeePassXC.exe".to_string()],
            restore_clipboard_after_paste: true,
            ..Settings::default()
        };

        storage.save_settings(&settings).expect("save settings");
        let loaded = storage.load_settings();
        assert_eq!(loaded, settings);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 两个热键相同被拒绝() {
        let settings = Settings {
            launcher_hotkey: "Alt+V".to_string(),
            clipboard_hotkey: "Alt+V".to_string(),
            ..Settings::default()
        };
        assert!(settings.validate().is_err());
    }

    /// IPC 契约测试：验证 Rust 序列化字段集合与前端 fixture 一致
    ///
    /// fixture 文件存储在 src/lib/contract/*.keys.json，前端测试读取同一份比对。
    /// 任一侧删除/重命名字段都会导致测试失败。
    #[test]
    #[allow(non_snake_case)]
    fn ClipboardItem字段集合与前端fixture一致() {
        let fixture = include_str!("../../src/lib/contract/ClipboardItem.keys.json");
        let expected: Vec<String> = serde_json::from_str(fixture).expect("parse fixture");

        let item = ClipboardItem {
            id: 1,
            kind: ClipKind::Text,
            preview: String::new(),
            created_at: 0,
            last_copied_at: 0,
            copy_count: 1,
            pinned: false,
            sensitive: false,
            truncated: false,
            byte_size: 0,
            thumb_path: None,
        };

        let value = serde_json::to_value(&item).expect("serialize");
        let mut actual: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        actual.sort();

        let mut expected_sorted = expected;
        expected_sorted.sort();

        assert_eq!(actual, expected_sorted);
    }

    #[test]
    #[allow(non_snake_case)]
    fn ClipboardDetail字段集合与前端fixture一致() {
        let fixture = include_str!("../../src/lib/contract/ClipboardDetail.keys.json");
        let expected: Vec<String> = serde_json::from_str(fixture).expect("parse fixture");

        let detail = ClipboardDetail {
            id: 1,
            kind: ClipKind::Text,
            preview: String::new(),
            text_body: None,
            html: None,
            rtf: None,
            file_list: None,
            file_exists: None,
            blob_path: None,
            thumb_path: None,
            byte_size: 0,
            created_at: 0,
            last_copied_at: 0,
            copy_count: 1,
            pinned: false,
            truncated: false,
        };

        let value = serde_json::to_value(&detail).expect("serialize");
        let mut actual: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        actual.sort();

        let mut expected_sorted = expected;
        expected_sorted.sort();

        assert_eq!(actual, expected_sorted);
    }

    #[test]
    #[allow(non_snake_case)]
    fn ClipboardListResult字段集合与前端fixture一致() {
        let fixture = include_str!("../../src/lib/contract/ClipboardListResult.keys.json");
        let expected: Vec<String> = serde_json::from_str(fixture).expect("parse fixture");

        let result = ClipboardListResult {
            items: vec![],
            total: 0,
        };

        let value = serde_json::to_value(&result).expect("serialize");
        let mut actual: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        actual.sort();

        let mut expected_sorted = expected;
        expected_sorted.sort();

        assert_eq!(actual, expected_sorted);
    }

    #[test]
    #[allow(non_snake_case)]
    fn Settings字段集合与前端fixture一致() {
        let fixture = include_str!("../../src/lib/contract/Settings.keys.json");
        let expected: Vec<String> = serde_json::from_str(fixture).expect("parse fixture");

        let settings = Settings::default();

        let value = serde_json::to_value(&settings).expect("serialize");
        let mut actual: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        actual.sort();

        let mut expected_sorted = expected;
        expected_sorted.sort();

        assert_eq!(actual, expected_sorted);
    }

    #[test]
    #[allow(non_snake_case)]
    fn AppIndexRebuildResult字段集合与前端fixture一致() {
        let fixture = include_str!("../../src/lib/contract/AppIndexRebuildResult.keys.json");
        let expected: Vec<String> = serde_json::from_str(fixture).expect("parse fixture");

        let result = AppIndexRebuildResult { count: 0 };

        let value = serde_json::to_value(result).expect("serialize");
        let mut actual: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        actual.sort();

        let mut expected_sorted = expected;
        expected_sorted.sort();

        assert_eq!(actual, expected_sorted);
    }

    #[test]
    #[allow(non_snake_case)]
    fn LauncherItem字段集合与前端fixture一致() {
        let fixture = include_str!("../../src/lib/contract/LauncherItem.keys.json");
        let expected: Vec<String> = serde_json::from_str(fixture).expect("parse fixture");

        let item = LauncherItem {
            key: "a.exe".to_string(),
            title: "Alpha".to_string(),
            subtitle: None,
            kind: LauncherKind::App,
            icon: None,
            score: 1.0,
        };

        let value = serde_json::to_value(&item).expect("serialize");
        let mut actual: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        actual.sort();

        let mut expected_sorted = expected;
        expected_sorted.sort();

        assert_eq!(actual, expected_sorted);
    }

    #[test]
    #[allow(non_snake_case)]
    fn LauncherQueryResult字段集合与前端fixture一致() {
        let fixture = include_str!("../../src/lib/contract/LauncherQueryResult.keys.json");
        let expected: Vec<String> = serde_json::from_str(fixture).expect("parse fixture");

        let result = LauncherQueryResult {
            items: vec![],
            hint: None,
        };

        let value = serde_json::to_value(&result).expect("serialize");
        let mut actual: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        actual.sort();

        let mut expected_sorted = expected;
        expected_sorted.sort();

        assert_eq!(actual, expected_sorted);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 启动器结果类型序列化为前端约定值() {
        assert_eq!(
            serde_json::to_string(&LauncherKind::Calc).expect("serialize calc"),
            "\"calc\""
        );
        assert_eq!(
            serde_json::to_string(&LauncherKind::TranslateWeb).expect("serialize translate-web"),
            "\"translate-web\""
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn ScreenshotPayload字段集合与前端fixture一致() {
        let fixture = include_str!("../../src/lib/contract/ScreenshotPayload.keys.json");
        let expected: Vec<String> = serde_json::from_str(fixture).expect("parse fixture");

        let payload = ScreenshotPayload {
            shot_id: 1,
            png_base64: String::new(),
            width: 0,
            height: 0,
            windows: vec![],
            cursor: None,
        };

        let value = serde_json::to_value(&payload).expect("serialize");
        let mut actual: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        actual.sort();

        let mut expected_sorted = expected;
        expected_sorted.sort();

        assert_eq!(actual, expected_sorted);
    }
}
