//! 终端命令宏：配置模型、校验与调用匹配。
//!
//! 这里只放纯逻辑，主程序与 `quick-cli` 共用，避免两边匹配规则漂移。
//!
//! 名称可以包含子命令，例如 `g p` / `g c`。终端入口按第一个 token 生成，
//! 调用时按「最长名称前缀」匹配，剩余参数交给模板中的 `$1` / `$@`。

use serde::{Deserialize, Serialize};

/// 自定义命令上限
pub const MAX_CUSTOM_COMMANDS: usize = 50;
/// 单个名称最大字符数
pub const MAX_NAME_LEN: usize = 96;
/// 单个 token 最大字符数
pub const MAX_TOKEN_LEN: usize = 32;
/// 名称最多包含的 token 数
pub const MAX_NAME_TOKENS: usize = 3;
/// 模板最大字符数
pub const MAX_TEMPLATE_LEN: usize = 4096;

/// 一条终端命令配置
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomCommand {
    /// 终端里输入的名称，可以含子命令，如 `g c`
    pub name: String,
    /// 由 POSIX sh 执行的命令模板
    pub template: String,
}

/// 名称是否只由 shell 安全字符组成
///
/// 入口文件名直接使用第一个 token，因此不允许空格、路径分隔符和引号。
fn valid_token(token: &str) -> bool {
    if token.is_empty() || token.len() > MAX_TOKEN_LEN {
        return false;
    }
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

/// Windows 保留设备名不能作为入口文件名
fn windows_reserved(token: &str) -> bool {
    let upper = token.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// shell / 解释器名不能作为导入命令的入口：
///
/// - PATH 被放到最前，同名入口会劫持系统命令；
/// - Windows 上 `sh` 入口会让 quick-cli 的 `find_sh()` 找到自己，形成递归。
///
/// 只用于导入与前端新增校验；不参与已存设置的加载校验，
/// 避免旧版本已配置的同类命令在升级时导致整份设置回退默认值。
pub fn is_shell_entry_name(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "sh" | "bash" | "zsh" | "fish" | "dash" | "cmd" | "powershell" | "pwsh"
    )
}

/// 把名称拆成 token；非法时返回 `None`
pub fn parse_name(name: &str) -> Option<Vec<&str>> {
    let tokens: Vec<&str> = name.split_whitespace().collect();
    if tokens.is_empty() || tokens.len() > MAX_NAME_TOKENS {
        return None;
    }
    if tokens.iter().any(|token| !valid_token(token)) {
        return None;
    }
    let first = tokens[0].to_ascii_lowercase();
    if first == "quick-cli" || windows_reserved(&first) {
        return None;
    }
    Some(tokens)
}

/// 名称的第一个 token（生成终端入口用）
pub fn entry_token(command: &CustomCommand) -> Option<&str> {
    parse_name(&command.name).and_then(|tokens| tokens.first().copied())
}

/// 校验整份命令列表；错误信息可直接展示
pub fn validate_custom_commands(commands: &[CustomCommand]) -> Result<(), String> {
    if commands.len() > MAX_CUSTOM_COMMANDS {
        return Err(format!("自定义命令最多 {} 条", MAX_CUSTOM_COMMANDS));
    }

    let mut seen = std::collections::HashSet::new();
    let mut entry_names: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for command in commands {
        if command.name.trim() != command.name {
            return Err("命令名称不能含首尾空格".to_string());
        }
        if command.name.len() > MAX_NAME_LEN {
            return Err("命令名称过长".to_string());
        }
        let Some(tokens) = parse_name(&command.name) else {
            return Err(format!(
                "命令名称「{}」不合法：需为 1-{} 个由字母、数字、_ 或 - 组成的词",
                command.name, MAX_NAME_TOKENS
            ));
        };

        let normalized = tokens.join(" ").to_ascii_lowercase();
        if !seen.insert(normalized) {
            return Err(format!("命令名称「{}」重复", command.name));
        }

        // 同一入口在 Linux 上是区分大小写的文件名，首词大小写必须一致，
        // 否则 `G c` 与 `g p` 只会有其中一个入口可用。
        let first = tokens[0].to_string();
        let key = first.to_ascii_lowercase();
        if let Some(existing) = entry_names.get(&key) {
            if existing != &first {
                return Err(format!(
                    "同一入口的命令首词大小写需一致：{} 与 {}",
                    existing, first
                ));
            }
        } else {
            entry_names.insert(key, first);
        }

        if command.template.trim().is_empty() {
            return Err(format!("命令「{}」的执行内容不能为空", command.name));
        }
        if command.template.len() > MAX_TEMPLATE_LEN {
            return Err(format!("命令「{}」的执行内容过长", command.name));
        }
        if command.template.contains('\0') {
            return Err(format!("命令「{}」的执行内容不能包含空字符", command.name));
        }
    }

    Ok(())
}

/// 按最长名称前缀匹配调用。
///
/// `invocation` 是入口 token 加上用户在终端里输入的后续参数，例如
/// `["g", "c", "aaa"]`。返回命中的命令与额外参数起始下标。
pub fn match_custom_command<'a>(
    commands: &'a [CustomCommand],
    invocation: &[String],
) -> Option<(&'a CustomCommand, usize)> {
    let mut best: Option<(&CustomCommand, usize)> = None;

    for command in commands {
        let Some(tokens) = parse_name(&command.name) else {
            continue;
        };
        if tokens.len() > invocation.len() {
            continue;
        }
        if !tokens
            .iter()
            .zip(invocation.iter())
            .all(|(expected, actual)| expected.eq_ignore_ascii_case(actual))
        {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|(_, best_len)| tokens.len() > *best_len)
        {
            best = Some((command, tokens.len()));
        }
    }

    best
}

/// 同一入口 token 下的命令（用于用户输入不完整时提示）
pub fn commands_for_entry<'a>(
    commands: &'a [CustomCommand],
    entry: &str,
) -> Vec<&'a CustomCommand> {
    commands
        .iter()
        .filter(|command| {
            entry_token(command)
                .map(|token| token.eq_ignore_ascii_case(entry))
                .unwrap_or(false)
        })
        .collect()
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

    #[test]
    #[allow(non_snake_case)]
    fn 合法的子命令名称通过() {
        let commands = vec![
            command("g p", "git add . && git push"),
            command("g c", "git add . && git commit -m \"${1:-feat}\""),
        ];
        assert!(validate_custom_commands(&commands).is_ok());
        assert_eq!(entry_token(&commands[0]), Some("g"));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 非法名称被拒绝() {
        for name in ["", " g p", "g/c", "g c d e", "quick-cli", "CON", "-g"] {
            let result = validate_custom_commands(&[command(name, "echo ok")]);
            assert!(result.is_err(), "{name} 应被拒绝");
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn 名称忽略大小写去重() {
        let commands = vec![command("g c", "echo 1"), command("G C", "echo 2")];
        assert!(validate_custom_commands(&commands).is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 已存量的shell命令仍可通过设置校验() {
        // 旧版本允许；设置加载校验不能因此回退默认值，导入侧单独拦截
        assert!(validate_custom_commands(&[command("sh", "echo ok")]).is_ok());
        assert!(is_shell_entry_name("SH"));
        assert!(is_shell_entry_name("powershell"));
        assert!(!is_shell_entry_name("git"));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 同一入口首词大小写必须一致() {
        let commands = vec![command("G c", "echo 1"), command("g p", "echo 2")];
        assert!(validate_custom_commands(&commands).is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 执行内容为空被拒绝() {
        assert!(validate_custom_commands(&[command("g c", "   ")]).is_err());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 按最长前缀匹配并保留额外参数() {
        let commands = vec![
            command("g", "echo base"),
            command("g c", "echo commit"),
            command("g p", "echo push"),
        ];

        let invocation = vec!["g".to_string(), "c".to_string(), "aaa".to_string()];
        let (matched, consumed) = match_custom_command(&commands, &invocation).expect("match");
        assert_eq!(matched.name, "g c");
        assert_eq!(consumed, 2);
        assert_eq!(&invocation[consumed..], &["aaa".to_string()]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 没有子命令时回退到顶层命令() {
        let commands = vec![command("g", "echo base")];
        let invocation = vec!["g".to_string()];
        let (matched, consumed) = match_custom_command(&commands, &invocation).expect("match");
        assert_eq!(matched.name, "g");
        assert_eq!(consumed, 1);
    }
}
