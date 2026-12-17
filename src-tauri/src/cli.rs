//! `quick-cli` 的入口逻辑。
//!
//! 终端入口把命令名（或 `--as <name>`）和额外参数传进来，这里读取设置库、
//! 按最长名称前缀匹配，然后交给 `sh -c` 在当前终端运行。

use crate::command_macros::{commands_for_entry, match_custom_command, CustomCommand};
use crate::platform::commands::execute_template;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize, Default)]
struct StoredSettings {
    #[serde(default)]
    custom_commands: Vec<CustomCommand>,
}

/// 数据目录：与主程序一致；测试可用 `QUICK_DATA_DIR` 覆盖
pub fn data_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("QUICK_DATA_DIR") {
        return Ok(PathBuf::from(dir));
    }
    dirs::data_dir()
        .map(|dir| dir.join("quick"))
        .ok_or_else(|| "无法定位 Quick 数据目录".to_string())
}

fn load_commands_from_db(db_path: &Path) -> Result<Vec<CustomCommand>, String> {
    use rusqlite::{Connection, OpenFlags};

    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| format!("打开 Quick 设置库失败：{}", error))?;
    let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
    let json: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|error| format!("读取 Quick 设置失败：{}", error))?;
    let Some(json) = json else {
        return Ok(Vec::new());
    };
    let settings: StoredSettings =
        serde_json::from_str(&json).map_err(|error| format!("解析 Quick 设置失败：{}", error))?;
    Ok(settings.custom_commands)
}

/// 从 `argv` 解析调用名称与额外参数
pub fn parse_invocation(args: &[String]) -> Option<(String, Vec<String>)> {
    if args.get(1).map(String::as_str) == Some("--as") {
        let name = args.get(2)?.clone();
        return Some((name, args.get(3..).unwrap_or_default().to_vec()));
    }

    let program = args.first()?;
    let stem = Path::new(program)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(program)
        .to_string();
    if stem.eq_ignore_ascii_case("quick-cli") {
        return None;
    }
    Some((stem, args.get(1..).unwrap_or_default().to_vec()))
}

fn run_with(args: &[String], db_path: &Path) -> Result<i32, String> {
    let Some((entry, extra_args)) = parse_invocation(args) else {
        return Err("请通过 Quick 生成的命令入口调用 quick-cli".to_string());
    };

    let commands = load_commands_from_db(db_path)?;
    let mut invocation = Vec::with_capacity(extra_args.len() + 1);
    invocation.push(entry.clone());
    invocation.extend(extra_args.iter().cloned());

    let Some((command, consumed)) = match_custom_command(&commands, &invocation) else {
        let related = commands_for_entry(&commands, &entry);
        if related.is_empty() {
            return Err(format!("未找到命令：{}", entry));
        }
        let names: Vec<&str> = related.iter().map(|item| item.name.as_str()).collect();
        return Err(format!(
            "未找到命令：{}\n可用：{}",
            invocation.join(" "),
            names.join("、")
        ));
    };

    let passthrough = invocation[consumed..].to_vec();
    execute_template(&command.template, &passthrough)
}

/// 进程入口；返回退出码
pub fn run() -> i32 {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let data_dir = match data_dir() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("quick: {}", error);
            return 127;
        }
    };
    let db_path = data_dir.join("quick.db");

    match run_with(&args, &db_path) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("quick: {}", error);
            // 与 shell 的 command not found / 无法执行惯例一致
            127
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(non_snake_case)]
    fn 从入口文件名解析命令并保留参数() {
        let args = vec![
            "/home/me/.local/share/quick/bin/g".to_string(),
            "c".into(),
            "aaa".into(),
        ];
        let (name, extra) = parse_invocation(&args).expect("parse");
        assert_eq!(name, "g");
        assert_eq!(extra, vec!["c".to_string(), "aaa".to_string()]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 支持as参数指定名称() {
        let args = vec![
            "C:\\quick\\quick-cli.exe".to_string(),
            "--as".into(),
            "g".into(),
            "p".into(),
        ];
        let (name, extra) = parse_invocation(&args).expect("parse");
        assert_eq!(name, "g");
        assert_eq!(extra, vec!["p".to_string()]);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 直接运行CLI不当作命令() {
        let args = vec!["quick-cli".to_string()];
        assert!(parse_invocation(&args).is_none());
    }
}
