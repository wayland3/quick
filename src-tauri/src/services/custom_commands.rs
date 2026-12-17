//! 终端命令宏的运行时同步。
//!
//! 设置变更或应用启动时调用：把 `quick-cli` 复制到数据目录的 `bin/`，
//! 按命令名称的第一个 token 生成入口，并把 bin 目录加入用户 PATH。

use crate::command_macros::{entry_token, CustomCommand};
use crate::platform::commands;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// 当前可执行文件同目录下的 CLI 文件名
fn sibling_cli_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidate = dir.join(commands::cli_file_name());
    usable_cli(&candidate).then_some(candidate)
}

/// 空文件是构建期的 externalBin 占位符，不能当 CLI 安装
fn usable_cli(path: &Path) -> bool {
    path.metadata()
        .map(|metadata| metadata.is_file() && metadata.len() > 0)
        .unwrap_or(false)
}

/// 在给定目录中寻找随应用分发的 quick-cli
pub fn locate_cli_source(extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("QUICK_CLI_SOURCE") {
        let path = PathBuf::from(explicit);
        if usable_cli(&path) {
            return Some(path);
        }
    }
    if let Some(path) = sibling_cli_path() {
        return Some(path);
    }
    for dir in extra_dirs {
        for candidate in [
            dir.join(commands::cli_file_name()),
            dir.join("binaries").join(commands::cli_file_name()),
            dir.join("resources").join(commands::cli_file_name()),
        ] {
            if usable_cli(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// 把 CLI 复制到专用 bin 目录；已存在且复制失败时保留旧版本继续工作
fn install_cli(source: &Path, dest: &Path) -> Result<(), String> {
    if source == dest {
        return Ok(());
    }
    match std::fs::copy(source, dest) {
        Ok(_) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755));
            }
            Ok(())
        }
        Err(error) if usable_cli(dest) => {
            log::warn!(
                "update quick-cli failed, keeping existing binary: {}",
                error
            );
            Ok(())
        }
        Err(error) => Err(format!("安装 quick-cli 失败：{}", error)),
    }
}

/// 一次同步的结果：调用方据此决定是否提示用户重开终端
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncOutcome {
    /// 本次是否首次（或重新）把 bin 目录写入了 PATH
    pub path_added: bool,
}

/// 同步 CLI、入口与 PATH。
pub fn reconcile(
    data_dir: &Path,
    cli_source: &Path,
    custom_commands: &[CustomCommand],
) -> Result<SyncOutcome, String> {
    let bin_dir = commands::bin_dir(data_dir);
    std::fs::create_dir_all(&bin_dir).map_err(|error| format!("创建命令目录失败：{}", error))?;

    let cli = commands::cli_path(&bin_dir);
    install_cli(cli_source, &cli)?;

    let mut seen = HashSet::new();
    let tokens: Vec<String> = custom_commands
        .iter()
        .filter_map(entry_token)
        .filter(|token| seen.insert(token.to_ascii_lowercase()))
        .map(ToOwned::to_owned)
        .collect();

    commands::sync_entries(&bin_dir, &cli, &tokens)?;
    if tokens.is_empty() {
        // 没有命令时不改动用户 PATH；首次添加命令时会再同步
        return Ok(SyncOutcome { path_added: false });
    }
    let path_added = commands::ensure_path(&bin_dir)?;
    Ok(SyncOutcome { path_added })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let unique = format!(
            "quick-reconcile-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        );
        std::env::temp_dir().join(unique)
    }

    #[test]
    #[allow(non_snake_case)]
    fn 复制CLI时保留已有二进制作为回退() {
        let source = temp_dir("source");
        let dest_dir = temp_dir("dest");
        std::fs::create_dir_all(&source).expect("create source");
        std::fs::create_dir_all(&dest_dir).expect("create dest");
        let source_file = source.join("quick-cli");
        let dest_file = dest_dir.join("quick-cli");
        std::fs::write(&source_file, b"v1").expect("write source");
        std::fs::write(&dest_file, b"v0").expect("write dest");

        install_cli(&source_file, &dest_file).expect("install");
        assert_eq!(std::fs::read(&dest_file).expect("read"), b"v1");

        let _ = std::fs::remove_dir_all(source);
        let _ = std::fs::remove_dir_all(dest_dir);
    }

    #[test]
    fn empty_commands_do_not_touch_path() {
        let source_dir = temp_dir("empty-source");
        let data_dir = temp_dir("empty-data");
        std::fs::create_dir_all(&source_dir).expect("create source");
        let source = source_dir.join(commands::cli_file_name());
        std::fs::write(&source, b"cli").expect("write cli");

        let outcome = reconcile(&data_dir, &source, &[]).expect("reconcile");
        assert!(!outcome.path_added);
        assert!(commands::cli_path(&commands::bin_dir(&data_dir)).is_file());

        let _ = std::fs::remove_dir_all(source_dir);
        let _ = std::fs::remove_dir_all(data_dir);
    }
}
