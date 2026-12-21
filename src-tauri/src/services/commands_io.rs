//! 终端命令的导出 / 导入文档。
//!
//! 只负责文档的序列化、解析与文件读写，不碰设置库：
//! 导出从 `SettingsCache` 取权威列表，导入解析后由前端预览、再走
//! `settings_update` 落库（复用校验、缓存刷新与入口/PATH 对账）。
//!
//! 导入采用「整包拒绝」：任何条目问题都会进入 `issues`，前端据此禁用确认。

use crate::command_macros::{
    entry_token, is_shell_entry_name, parse_name, validate_custom_commands, CustomCommand,
    MAX_CUSTOM_COMMANDS,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;

/// 文档格式标识，防止把任意 JSON 当成命令文件
pub const EXPORT_FORMAT: &str = "quick.custom-commands";
/// 当前文档版本；更高的版本拒绝导入
pub const EXPORT_VERSION: u32 = 1;
/// 导入文件大小上限（1MB），防止误选大文件把内存打满
const MAX_IMPORT_FILE_BYTES: u64 = 1024 * 1024;

/// 导入结果：通过校验的命令与逐条问题
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportDocument {
    pub commands: Vec<CustomCommand>,
    pub issues: Vec<String>,
    /// 入口名会覆盖 PATH 中已有的可执行文件（导入前需要用户确认）
    #[serde(default)]
    pub shadowed: Vec<ShadowedEntry>,
}

/// 一个会抢占系统命令的入口
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowedEntry {
    pub token: String,
    pub path: String,
}

/// 导出文件结构
#[derive(Debug, Serialize)]
struct ExportDocument<'a> {
    format: &'a str,
    version: u32,
    exported_at: String,
    commands: &'a [CustomCommand],
}

/// 读取时先宽松解析，便于区分「不是 Quick 文件」与「某条命令不合法」
#[derive(Debug, Deserialize)]
struct RawDocument {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    commands: Option<Vec<serde_json::Value>>,
}

/// 序列化命令列表为导出文档（UTF-8、两空格缩进、末尾换行，方便进 Git 看 diff）
pub fn encode_export(commands: &[CustomCommand]) -> Result<String, String> {
    let document = ExportDocument {
        format: EXPORT_FORMAT,
        version: EXPORT_VERSION,
        exported_at: chrono::Local::now().to_rfc3339(),
        commands,
    };
    let mut text = serde_json::to_string_pretty(&document)
        .map_err(|error| format!("序列化命令失败：{}", error))?;
    text.push('\n');
    Ok(text)
}

/// 解析导入文档。
///
/// - `Err`：文件级问题（不是 JSON、format/version 不符、缺少 commands），整份不可用
/// - `Ok` 且 `issues` 非空：部分/全部条目不合法，前端整包拒绝
pub fn parse_import(text: &str) -> Result<ImportDocument, String> {
    // Windows 记事本可能带 BOM
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let raw: RawDocument =
        serde_json::from_str(text).map_err(|error| format!("不是有效的 JSON：{}", error))?;

    match raw.format.as_deref() {
        Some(EXPORT_FORMAT) => {}
        Some(other) => return Err(format!("这不是 Quick 命令文件（format = {}）", other)),
        None => return Err("这不是 Quick 命令文件（缺少 format）".to_string()),
    }

    match raw.version {
        Some(EXPORT_VERSION) => {}
        Some(version) if version > EXPORT_VERSION => {
            return Err(format!(
                "文件版本过新（v{}），请升级 Quick 后再导入",
                version
            ))
        }
        Some(version) => return Err(format!("不支持的文件版本（v{}）", version)),
        None => return Err("文件缺少 version 字段".to_string()),
    }

    let Some(entries) = raw.commands else {
        return Err("文件缺少 commands 字段".to_string());
    };

    let mut commands = Vec::with_capacity(entries.len());
    let mut issues = Vec::new();

    for (index, entry) in entries.into_iter().enumerate() {
        let position = index + 1;
        let parsed: CustomCommand = match serde_json::from_value(entry) {
            Ok(command) => command,
            Err(_) => {
                issues.push(format!(
                    "第 {} 条：缺少 name 或 template，或字段类型不正确",
                    position
                ));
                continue;
            }
        };
        // 单条校验复用后端规则；错误文案已可直接展示
        if let Err(reason) = validate_custom_commands(std::slice::from_ref(&parsed)) {
            issues.push(format!("第 {} 条：{}", position, reason));
            continue;
        }
        let Some(tokens) = parse_name(&parsed.name) else {
            // 单条校验已保证可解析，这里只是保守兜底
            issues.push(format!("第 {} 条：命令名称不合法", position));
            continue;
        };
        // shell / 解释器入口不在设置加载时禁止（避免旧配置回退默认），
        // 但导入他人文件时必须挡住
        if is_shell_entry_name(tokens[0]) {
            issues.push(format!(
                "第 {} 条：「{}」是 shell / 解释器保留名称，不能作为命令入口",
                position, tokens[0]
            ));
            continue;
        }
        // 名称规范化：词间空白折叠成单个空格，与设置页保存后的形态一致
        commands.push(CustomCommand {
            name: tokens.join(" "),
            template: parsed.template,
        });
    }

    // 条目都合法后再做列表级校验（文件内重名、首词大小写、50 条上限）。
    // 有条目问题时跳过：此时 commands 已剔除非法条目，序号会对不上原文件。
    if issues.is_empty() {
        collect_list_issues(&commands, &mut issues);
    }

    Ok(ImportDocument {
        commands,
        issues,
        shadowed: Vec::new(),
    })
}

/// 收集列表级问题，尽量一次列全而不是只报第一条
fn collect_list_issues(commands: &[CustomCommand], issues: &mut Vec<String>) {
    if commands.len() > MAX_CUSTOM_COMMANDS {
        issues.push(format!(
            "导入后共 {} 条，自定义命令最多 {} 条",
            commands.len(),
            MAX_CUSTOM_COMMANDS
        ));
    }

    let mut name_positions: HashMap<String, usize> = HashMap::new();
    let mut entry_spellings: HashMap<String, String> = HashMap::new();

    for (index, command) in commands.iter().enumerate() {
        let position = index + 1;
        let Some(tokens) = parse_name(&command.name) else {
            continue;
        };
        let normalized = tokens.join(" ").to_ascii_lowercase();
        if let Some(first) = name_positions.get(&normalized) {
            issues.push(format!(
                "第 {} 条：命令名称「{}」与第 {} 条重复",
                position, command.name, first
            ));
        } else {
            name_positions.insert(normalized, position);
        }

        let first = tokens[0].to_string();
        let key = first.to_ascii_lowercase();
        match entry_spellings.get(&key) {
            Some(existing) if existing != &first => issues.push(format!(
                "第 {} 条：同一入口的命令首词大小写需一致（{} 与 {}）",
                position, existing, first
            )),
            Some(_) => {}
            None => {
                entry_spellings.insert(key, first);
            }
        }
    }

    // 规则漂移兜底：上面的收集若遗漏，用后端整表校验补一条
    if issues.is_empty() {
        if let Err(reason) = validate_custom_commands(commands) {
            issues.push(format!("导入内容不合法：{}", reason));
        }
    }
}

/// 找出会抢占系统同名命令的入口。
///
/// 只检查本地尚未使用的入口 token：本地已有的入口是用户现状，不重复提醒；
/// 跳过 Quick 自己的 bin 目录，避免把已生成的入口当成系统命令。
pub fn shadowed_entries(
    incoming: &[CustomCommand],
    local: &[CustomCommand],
    bin_dir: &Path,
) -> Vec<ShadowedEntry> {
    collect_shadowed_entries(incoming, local, |token| {
        crate::platform::commands::find_executable_in_path(token, bin_dir)
    })
}

fn collect_shadowed_entries(
    incoming: &[CustomCommand],
    local: &[CustomCommand],
    lookup: impl Fn(&str) -> Option<std::path::PathBuf>,
) -> Vec<ShadowedEntry> {
    let local_tokens: HashSet<String> = local
        .iter()
        .filter_map(entry_token)
        .map(|token| token.to_ascii_lowercase())
        .collect();

    let mut seen = HashSet::new();
    let mut shadowed = Vec::new();
    for command in incoming {
        let Some(token) = entry_token(command) else {
            continue;
        };
        let key = token.to_ascii_lowercase();
        if local_tokens.contains(&key) || !seen.insert(key) {
            continue;
        }
        if let Some(path) = lookup(token) {
            shadowed.push(ShadowedEntry {
                token: token.to_string(),
                path: path.to_string_lossy().into_owned(),
            });
        }
    }
    shadowed
}

/// 读取并解析导入文件（限 1MB、UTF-8）
pub fn read_import_file(path: &Path) -> Result<ImportDocument, String> {
    let file = std::fs::File::open(path).map_err(|error| format!("读取文件失败：{}", error))?;
    // metadata 只用于提前拒绝；真正读取时再 take(MAX+1)，避免误选大文件时先分配整个文件
    if let Ok(metadata) = file.metadata() {
        if metadata.len() > MAX_IMPORT_FILE_BYTES {
            return Err(format!(
                "文件过大（超过 {}KB）",
                MAX_IMPORT_FILE_BYTES / 1024
            ));
        }
    }

    let mut bytes = Vec::new();
    file.take(MAX_IMPORT_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("读取文件失败：{}", error))?;
    if bytes.len() as u64 > MAX_IMPORT_FILE_BYTES {
        return Err(format!(
            "文件过大（超过 {}KB）",
            MAX_IMPORT_FILE_BYTES / 1024
        ));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return Err("文件是 UTF-16 编码，请在编辑器中另存为 UTF-8 后再导入".to_string());
    }
    let text = String::from_utf8(bytes).map_err(|_| "文件不是 UTF-8 编码".to_string())?;
    parse_import(&text)
}

/// 序列化并写入导出文件
///
/// 模板可能含 token / 内部地址，Unix 下按 0600 创建，避免同机其他用户可读。
pub fn write_export_file(path: &Path, commands: &[CustomCommand]) -> Result<(), String> {
    let text = encode_export(commands)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| format!("创建目录失败：{}", error))?;
        }
    }

    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut file = options
        .open(path)
        .map_err(|error| format!("写入文件失败：{}", error))?;
    // mode 只对新文件生效；覆盖旧文件时也要收紧权限
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("设置文件权限失败：{}", error))?;
    }
    file.write_all(text.as_bytes())
        .map_err(|error| format!("写入文件失败：{}", error))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(name: &str, template: &str) -> CustomCommand {
        CustomCommand {
            name: name.to_string(),
            template: template.to_string(),
        }
    }

    fn document(commands: &[CustomCommand]) -> String {
        format!(
            "{{\"format\":\"{}\",\"version\":1,\"commands\":{}}}",
            EXPORT_FORMAT,
            serde_json::to_string(commands).expect("serialize commands")
        )
    }

    fn temp_path(tag: &str) -> std::path::PathBuf {
        let unique = format!(
            "quick-commands-io-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        );
        std::env::temp_dir().join(unique).join("commands.json")
    }

    #[test]
    #[allow(non_snake_case)]
    fn 导出再导入得到同一份命令() {
        let commands = vec![
            command("g c", "git add . && git commit -m \"${1:-feat}\""),
            command("g p", "git push"),
        ];
        let text = encode_export(&commands).expect("encode");
        assert!(text.contains("\"format\": \"quick.custom-commands\""));
        assert!(text.contains("\"version\": 1"));
        assert!(text.ends_with("}\n"));

        let parsed = parse_import(&text).expect("parse");
        assert!(parsed.issues.is_empty());
        assert_eq!(parsed.commands, commands);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 容忍BOM与未知字段() {
        let text = format!(
            "\u{feff}{{\"format\":\"{}\",\"version\":1,\"future\":true,\"commands\":[{{\"name\":\"g c\",\"template\":\"ls\",\"extra\":1}}]}}",
            EXPORT_FORMAT
        );
        let parsed = parse_import(&text).expect("parse");
        assert!(parsed.issues.is_empty());
        assert_eq!(parsed.commands, vec![command("g c", "ls")]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 非JSON与格式不符被拒绝() {
        assert!(parse_import("not json").is_err());
        assert!(parse_import("{\"format\":\"other\",\"version\":1,\"commands\":[]}").is_err());
        assert!(parse_import("{\"version\":1,\"commands\":[]}").is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 版本过新与缺失被拒绝() {
        assert!(parse_import(
            "{\"format\":\"quick.custom-commands\",\"version\":2,\"commands\":[]}"
        )
        .is_err());
        assert!(parse_import("{\"format\":\"quick.custom-commands\",\"commands\":[]}").is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 缺少commands字段被拒绝() {
        assert!(parse_import("{\"format\":\"quick.custom-commands\",\"version\":1}").is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 空命令列表可以导入() {
        let parsed = parse_import(&document(&[])).expect("parse");
        assert!(parsed.issues.is_empty());
        assert!(parsed.commands.is_empty());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 缺字段的条目标出序号() {
        let text = format!(
            "{{\"format\":\"{}\",\"version\":1,\"commands\":[{{\"name\":\"g c\",\"template\":\"ls\"}},{{\"name\":\"g p\"}}]}}",
            EXPORT_FORMAT
        );
        let parsed = parse_import(&text).expect("parse");
        assert_eq!(parsed.commands.len(), 1);
        assert_eq!(parsed.issues.len(), 1);
        assert!(
            parsed.issues[0].starts_with("第 2 条："),
            "{:?}",
            parsed.issues
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 非法名称与空模板被拒绝() {
        let parsed = parse_import(&document(&[
            command("g/c", "ls"),
            command("g p", "   "),
            command("quick-cli", "ls"),
        ]))
        .expect("parse");
        assert!(parsed.commands.is_empty());
        assert_eq!(parsed.issues.len(), 3);
        assert!(parsed.issues.iter().all(|issue| issue.contains("第 ")));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 入口冲突只提醒本地没有的入口且去重() {
        let incoming = vec![
            command("git", "ls"),
            command("g c", "ls"),
            command("git x", "ls"),
        ];
        let local = vec![command("g p", "ls")];
        let shadowed = collect_shadowed_entries(&incoming, &local, |token| {
            matches!(token, "git" | "g")
                .then(|| std::path::PathBuf::from(format!("/usr/bin/{token}")))
        });

        assert_eq!(shadowed.len(), 1, "{:?}", shadowed);
        assert_eq!(shadowed[0].token, "git");
        assert_eq!(shadowed[0].path, "/usr/bin/git");
    }

    #[test]
    #[allow(non_snake_case)]
    fn 导入拒绝shell入口名() {
        let parsed = parse_import(&document(&[command("sh", "ls"), command("bash x", "ls")]))
            .expect("parse");
        assert!(parsed.commands.is_empty());
        assert_eq!(parsed.issues.len(), 2);
        assert!(parsed.issues[0].contains("保留名称"), "{:?}", parsed.issues);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 文件内重名与首词大小写冲突被拒绝() {
        let duplicated =
            parse_import(&document(&[command("g c", "ls"), command("G C", "ls")])).expect("parse");
        assert!(!duplicated.issues.is_empty());

        let case_conflict =
            parse_import(&document(&[command("G c", "ls"), command("g p", "ls")])).expect("parse");
        assert!(!case_conflict.issues.is_empty());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 超过五十条被拒绝() {
        let commands: Vec<CustomCommand> = (0..51)
            .map(|index| command(&format!("g{}", index), "ls"))
            .collect();
        let parsed = parse_import(&document(&commands)).expect("parse");
        assert_eq!(parsed.issues.len(), 1);
        assert!(
            parsed.issues[0].contains("最多 50 条"),
            "{:?}",
            parsed.issues
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 导入名称折叠多余空白() {
        let parsed = parse_import(&document(&[command("  g   c  ", "ls")])).expect("parse");
        // 首尾空格违反现有规则，整条被拒；词间空白则被规范化
        assert!(parsed.commands.is_empty());
        assert!(parsed.issues[0].contains("首尾空格"), "{:?}", parsed.issues);

        let parsed = parse_import(&document(&[command("g   c", "ls")])).expect("parse");
        assert!(parsed.issues.is_empty(), "{:?}", parsed.issues);
        assert_eq!(parsed.commands[0].name, "g c");
    }

    #[test]
    #[allow(non_snake_case)]
    fn 导入文件拒绝UTF16与超大文件() {
        let utf16_path = temp_path("utf16");
        std::fs::create_dir_all(utf16_path.parent().expect("parent")).expect("create dir");
        std::fs::write(&utf16_path, [0xFF, 0xFE, b'{', 0x00]).expect("write utf16");
        let error = read_import_file(&utf16_path).expect_err("utf16");
        assert!(error.contains("UTF-8"), "{}", error);

        let large_path = temp_path("large");
        std::fs::create_dir_all(large_path.parent().expect("parent")).expect("create dir");
        std::fs::write(&large_path, vec![b'a'; 1024 * 1024 + 1]).expect("write large");
        let error = read_import_file(&large_path).expect_err("large");
        assert!(error.contains("过大"), "{}", error);

        // GBK 字节不是合法 UTF-8
        let gbk_path = temp_path("gbk");
        std::fs::create_dir_all(gbk_path.parent().expect("parent")).expect("create dir");
        std::fs::write(&gbk_path, [0xB9, 0xC8]).expect("write gbk");
        let error = read_import_file(&gbk_path).expect_err("gbk");
        assert!(error.contains("UTF-8"), "{}", error);

        if let Some(dir) = utf16_path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
        if let Some(dir) = large_path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
        if let Some(dir) = gbk_path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn 文件读写往返() {
        let path = temp_path("roundtrip");
        let commands = vec![command("g c", "git status")];
        write_export_file(&path, &commands).expect("write");

        let parsed = read_import_file(&path).expect("read");
        assert!(parsed.issues.is_empty());
        assert_eq!(parsed.commands, commands);

        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn 导入文件不存在时返回可读错误() {
        let path = temp_path("missing");
        let error = read_import_file(&path).expect_err("missing file");
        assert!(error.contains("读取文件失败"), "{}", error);
    }
}
