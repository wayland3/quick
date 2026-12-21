//! 终端命令宏的平台出口。
//!
//! - 维护专用 bin 目录里的同名入口（Windows 硬链接 / 轻量 `.cmd`，Linux 符号链接）
//! - 把 bin 目录加入当前用户 PATH
//! - `quick-cli` 通过 POSIX `sh -c` 执行模板，继承当前终端的 stdio 与工作目录

use std::path::{Path, PathBuf};

/// 专用 bin 目录
pub fn bin_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("bin")
}

/// 随应用复制的 CLI 文件名
pub fn cli_file_name() -> &'static str {
    if cfg!(windows) {
        "quick-cli.exe"
    } else {
        "quick-cli"
    }
}

/// 入口点使用的执行文件名（Linux 也是 quick-cli）
pub fn cli_path(bin_dir: &Path) -> PathBuf {
    bin_dir.join(cli_file_name())
}

/// 入口名可能命中的文件名（Windows 按 PATHEXT 探测）
fn executable_candidates(token: &str) -> Vec<String> {
    if !cfg!(windows) {
        return vec![token.to_string()];
    }

    let mut extensions = vec![String::new()];
    let path_ext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
    for extension in path_ext.split(';') {
        let extension = extension.trim().to_ascii_lowercase();
        if extension.is_empty() || extensions.contains(&extension) {
            continue;
        }
        extensions.push(extension);
    }
    extensions
        .into_iter()
        .map(|extension| format!("{token}{extension}"))
        .collect()
}

fn normalize_dir(value: &Path) -> String {
    value
        .to_string_lossy()
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .to_string()
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let (a, b) = (normalize_dir(a), normalize_dir(b));
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// 在给定 PATH 目录中查找与入口同名的可执行文件，跳过 Quick 自己的 bin 目录。
///
/// 导入命令时用来提示「这个入口会覆盖系统里的同名命令」，不参与执行。
pub fn find_executable_in_dirs<I>(token: &str, dirs: I, skip_dir: &Path) -> Option<PathBuf>
where
    I: IntoIterator<Item = PathBuf>,
{
    let candidates = executable_candidates(token);
    for dir in dirs {
        if same_dir(&dir, skip_dir) {
            continue;
        }
        for name in &candidates {
            let path = dir.join(name);
            if is_executable(&path) {
                return Some(path);
            }
        }
    }
    None
}

/// 在当前进程 PATH 中查找与入口同名的可执行文件
pub fn find_executable_in_path(token: &str, skip_dir: &Path) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    find_executable_in_dirs(token, std::env::split_paths(&path), skip_dir)
}

/// 读历史入口清单
fn read_manifest(bin_dir: &Path) -> Vec<String> {
    std::fs::read_to_string(bin_dir.join("entries.txt"))
        .map(|content| {
            content
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn write_manifest(bin_dir: &Path, tokens: &[String]) -> Result<(), String> {
    let content = tokens.join("\n");
    std::fs::write(bin_dir.join("entries.txt"), content)
        .map_err(|error| format!("写入命令入口清单失败：{}", error))
}

// ============================================================
// Windows 实现
// ============================================================
#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, LPARAM, WPARAM};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_SZ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn remove_entry(bin_dir: &Path, token: &str) {
        let _ = std::fs::remove_file(bin_dir.join(format!("{token}.exe")));
        let _ = std::fs::remove_file(bin_dir.join(format!("{token}.cmd")));
    }

    fn entry_exists(bin_dir: &Path, token: &str) -> bool {
        bin_dir.join(format!("{token}.exe")).is_file()
            || bin_dir.join(format!("{token}.cmd")).is_file()
    }

    fn create_entry(bin_dir: &Path, cli: &Path, token: &str) -> Result<(), String> {
        let exe_entry = bin_dir.join(format!("{token}.exe"));
        match std::fs::hard_link(cli, &exe_entry) {
            Ok(()) => Ok(()),
            Err(error) => {
                // 跨卷或文件系统不支持硬链接时退回轻量 cmd 入口。
                // 入口只负责把名称与实际参数交给 quick-cli，不包含模板。
                log::warn!(
                    "create command hardlink failed ({}), falling back to .cmd",
                    error
                );
                let cmd_entry = bin_dir.join(format!("{token}.cmd"));
                let content = format!(
                    "@echo off\r\n\"%~dp0{}\" --as {token} %*\r\nexit /b %ERRORLEVEL%\r\n",
                    cli_file_name()
                );
                std::fs::write(&cmd_entry, content)
                    .map_err(|error| format!("创建命令入口 {} 失败：{}", token, error))
            }
        }
    }

    /// 同步入口文件；只增删不重建已有入口，避免运行中的命令被文件锁影响
    pub fn sync_entries(bin_dir: &Path, cli: &Path, tokens: &[String]) -> Result<(), String> {
        std::fs::create_dir_all(bin_dir).map_err(|error| format!("创建命令目录失败：{}", error))?;

        let previous = read_manifest(bin_dir);
        for stale in previous.iter().filter(|token| !tokens.contains(token)) {
            remove_entry(bin_dir, stale);
        }

        for token in tokens {
            if !entry_exists(bin_dir, token) {
                create_entry(bin_dir, cli, token)?;
            }
        }

        write_manifest(bin_dir, tokens)
    }

    struct RegistryKey(HKEY);

    impl Drop for RegistryKey {
        fn drop(&mut self) {
            // SAFETY: 句柄由本结构独占，关闭后不再使用
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn open_environment_key() -> Result<RegistryKey, String> {
        let mut key = HKEY::default();
        let name = wide("Environment");
        // SAFETY: 名称以 NUL 结尾且只在调用期间使用；输出句柄由 RegistryKey 释放
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR::from_raw(name.as_ptr()),
                Some(0),
                KEY_READ | KEY_WRITE,
                &mut key,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("打开用户环境变量失败：0x{:08X}", status.0));
        }
        Ok(RegistryKey(key))
    }

    fn read_user_path(
        key: HKEY,
    ) -> Result<(String, windows::Win32::System::Registry::REG_VALUE_TYPE), String> {
        let name = wide("Path");
        let mut kind = REG_SZ;
        let mut len = 0u32;
        // SAFETY: 第一次查询只取长度，数据指针为空
        let status = unsafe {
            RegQueryValueExW(
                key,
                PCWSTR::from_raw(name.as_ptr()),
                None,
                Some(&mut kind),
                None,
                Some(&mut len),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok((String::new(), REG_EXPAND_SZ));
        }
        if status != ERROR_SUCCESS {
            return Err(format!("读取用户 PATH 失败：0x{:08X}", status.0));
        }
        if len == 0 {
            return Ok((String::new(), kind));
        }

        let mut buffer = vec![0u8; len as usize];
        // SAFETY: buffer 长度与 len 匹配
        let status = unsafe {
            RegQueryValueExW(
                key,
                PCWSTR::from_raw(name.as_ptr()),
                None,
                Some(&mut kind),
                Some(buffer.as_mut_ptr()),
                Some(&mut len),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("读取用户 PATH 失败：0x{:08X}", status.0));
        }

        let (pairs, _) = buffer.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        let text =
            String::from_utf16_lossy(units.split(|unit| *unit == 0).next().unwrap_or_default());
        Ok((text, kind))
    }

    fn path_contains(path: &str, dir: &str) -> bool {
        let expected = dir.trim_end_matches(['\\', '/']);
        path.split(';').any(|item| {
            let item = item.trim().trim_matches('"').trim_end_matches(['\\', '/']);
            !item.is_empty() && item.eq_ignore_ascii_case(expected)
        })
    }

    /// 把 bin 目录写入 HKCU\Environment\Path，并通知新进程环境变化。
    /// 返回 true 表示本次新增了 PATH 条目（已打开终端不会自动刷新）。
    pub fn ensure_path(bin_dir: &Path) -> Result<bool, String> {
        let dir = bin_dir.to_string_lossy().into_owned();
        let key = open_environment_key()?;
        let (current, kind) = read_user_path(key.0)?;
        if path_contains(&current, &dir) {
            return Ok(false);
        }

        let next = if current.trim().is_empty() {
            dir.clone()
        } else {
            // 放在最前，保证新开的终端优先命中用户配置的命令；
            // 名称冲突由用户自行负责（设置页会展示名称校验错误）。
            format!("{};{}", dir, current.trim_start_matches(';'))
        };
        let name = wide("Path");
        let units = wide(&next);
        let bytes =
            unsafe { std::slice::from_raw_parts(units.as_ptr().cast::<u8>(), units.len() * 2) };
        let value_type = if kind == REG_SZ {
            REG_SZ
        } else {
            REG_EXPAND_SZ
        };
        // SAFETY: bytes 与 units 长度匹配，调用期间存活
        let status = unsafe {
            RegSetValueExW(
                key.0,
                PCWSTR::from_raw(name.as_ptr()),
                Some(0),
                value_type,
                Some(bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("写入用户 PATH 失败：0x{:08X}", status.0));
        }

        let env_name = wide("Environment");
        // SAFETY: 广播只读消息；字符串在调用期间存活
        unsafe {
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(env_name.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                1000,
                None,
            );
        }
        Ok(true)
    }

    fn search_path(name: &str) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    }

    /// 查找 Git for Windows 的 sh.exe
    fn find_sh() -> Option<PathBuf> {
        if let Some(explicit) = std::env::var_os("QUICK_SH") {
            let path = PathBuf::from(explicit);
            if path.is_file() {
                return Some(path);
            }
        }
        if let Some(shell) = std::env::var_os("SHELL") {
            let path = PathBuf::from(shell);
            if path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| name.eq_ignore_ascii_case("sh.exe") || name.eq_ignore_ascii_case("sh"))
                .unwrap_or(false)
                && path.is_file()
            {
                return Some(path);
            }
        }
        if let Some(path) = search_path("sh.exe") {
            return Some(path);
        }

        let mut candidates = Vec::new();
        if let Some(git) = search_path("git.exe") {
            // 常见布局：<root>/cmd/git.exe → <root>/bin/sh.exe
            if let Some(cmd_dir) = git.parent() {
                if let Some(root) = cmd_dir.parent() {
                    candidates.push(root.join("bin").join("sh.exe"));
                    candidates.push(root.join("usr").join("bin").join("sh.exe"));
                }
            }
        }
        for env in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(env) {
                let base = PathBuf::from(base);
                candidates.push(base.join("Git").join("bin").join("sh.exe"));
                candidates.push(base.join("Programs").join("Git").join("bin").join("sh.exe"));
            }
        }
        candidates.into_iter().find(|path| path.is_file())
    }

    /// 由 sh 执行模板，额外参数作为 `$1`、`$2`…
    pub fn execute_template(template: &str, extra_args: &[String]) -> Result<i32, String> {
        let sh = find_sh().ok_or_else(|| {
            "未找到 POSIX sh。Windows 请安装 Git for Windows（自带 sh.exe），或设置 QUICK_SH 指向 sh.exe。"
                .to_string()
        })?;

        let status = std::process::Command::new(&sh)
            .arg("-c")
            .arg(template)
            .arg("quick")
            .args(extra_args)
            .status()
            .map_err(|error| format!("启动 sh 失败：{}", error))?;

        Ok(status.code().unwrap_or(1))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn path_contains_matches_case_insensitively_and_ignores_quotes() {
            let dir = r"C:\Users\Me\AppData\Roaming\quick\bin";
            assert!(path_contains(&format!(r#""{}";C:\Windows"#, dir), dir));
            assert!(path_contains(
                r"c:\users\me\appdata\roaming\quick\bin\;C:\Windows",
                dir
            ));
            assert!(!path_contains(r"C:\Windows;C:\Program Files", dir));
            assert!(!path_contains("", dir));
        }
    }
}

// ============================================================
// Linux 实现
// ============================================================
#[cfg(target_os = "linux")]
mod linux_impl {
    use super::*;
    use std::io::Write;

    fn remove_entry(bin_dir: &Path, token: &str) {
        let _ = std::fs::remove_file(bin_dir.join(token));
    }

    fn entry_exists(bin_dir: &Path, token: &str) -> bool {
        bin_dir.join(token).exists()
    }

    fn create_entry(bin_dir: &Path, cli: &Path, token: &str) -> Result<(), String> {
        let entry = bin_dir.join(token);
        std::os::unix::fs::symlink(cli, &entry)
            .map_err(|error| format!("创建命令入口 {} 失败：{}", token, error))
    }

    /// 同步入口文件；只增删不重建已有入口
    pub fn sync_entries(bin_dir: &Path, cli: &Path, tokens: &[String]) -> Result<(), String> {
        std::fs::create_dir_all(bin_dir).map_err(|error| format!("创建命令目录失败：{}", error))?;

        let previous = read_manifest(bin_dir);
        for stale in previous.iter().filter(|token| !tokens.contains(token)) {
            remove_entry(bin_dir, stale);
        }

        for token in tokens {
            if !entry_exists(bin_dir, token) {
                create_entry(bin_dir, cli, token)?;
            }
        }

        write_manifest(bin_dir, tokens)
    }

    /// shell 双引号内安全文本
    fn shell_escape(value: &str) -> String {
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`")
    }

    fn upsert_block(content: &str, block: &str) -> String {
        const START: &str = "# >>> quick commands >>>";
        const END: &str = "# <<< quick commands <<<";

        if let Some(start) = content.find(START) {
            // END 缺失说明旧标记块被截断：从 START 替换到文件末尾，
            // 避免在损坏块后面再追加一个块。
            let end = content[start..]
                .find(END)
                .map(|offset| start + offset + END.len())
                .unwrap_or(content.len());
            let mut next = String::new();
            next.push_str(&content[..start]);
            next.push_str(block);
            next.push_str(&content[end..]);
            return next;
        }

        let mut next = content.to_string();
        if !next.is_empty() && !next.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(block);
        next
    }

    fn rc_files() -> Result<Vec<PathBuf>, String> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "无法定位用户主目录（HOME）".to_string())?;
        let shell = std::env::var("SHELL").unwrap_or_default();
        let name = Path::new(&shell)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");

        let mut files = Vec::new();
        if name.contains("zsh") {
            files.push(home.join(".zshrc"));
        } else if name.contains("bash") {
            files.push(home.join(".bashrc"));
        } else {
            // 桌面环境启动时 SHELL 可能缺失：优先跟随已经存在的 shell 配置，
            // 都没有时才落到登录 shell 会读取的 .profile。
            for candidate in [".zshrc", ".bashrc"] {
                let path = home.join(candidate);
                if path.is_file() {
                    files.push(path);
                }
            }
            if files.is_empty() {
                files.push(home.join(".profile"));
            }
        }
        Ok(files)
    }

    fn ensure_rc_file(rc: &Path, dir: &str, block: &str) -> Result<bool, String> {
        let content = match std::fs::read_to_string(rc) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("读取 shell 配置失败：{}", error)),
        };
        if content.contains(&format!("\":{dir}:\"")) {
            return Ok(false);
        }
        let next = upsert_block(&content, block);
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(rc)
            .map_err(|error| format!("打开 shell 配置失败：{}", error))?;
        file.write_all(next.as_bytes())
            .map_err(|error| format!("写入 shell 配置失败：{}", error))?;
        Ok(true)
    }

    /// 在 shell 配置中幂等写入 PATH 块；已打开的终端需要重开或 source。
    /// 返回 true 表示本次至少写入了一个新的 PATH 块。
    pub fn ensure_path(bin_dir: &Path) -> Result<bool, String> {
        let dir = shell_escape(&bin_dir.to_string_lossy());
        let block = format!(
            "# >>> quick commands >>>\ncase \":$PATH:\" in\n  *\":{dir}:\"*) ;;\n  *) export PATH=\"{dir}:$PATH\" ;;\nesac\n# <<< quick commands <<<\n"
        );

        let mut changed = false;
        for rc in rc_files()? {
            changed |= ensure_rc_file(&rc, &dir, &block)?;
        }
        Ok(changed)
    }

    /// 由 sh 执行模板，额外参数作为 `$1`、`$2`…
    pub fn execute_template(template: &str, extra_args: &[String]) -> Result<i32, String> {
        let sh = if Path::new("/bin/sh").is_file() {
            PathBuf::from("/bin/sh")
        } else {
            PathBuf::from("sh")
        };
        let status = std::process::Command::new(sh)
            .arg("-c")
            .arg(template)
            .arg("quick")
            .args(extra_args)
            .status()
            .map_err(|error| format!("启动 sh 失败：{}", error))?;
        Ok(status.code().unwrap_or(1))
    }
}

#[cfg(target_os = "windows")]
pub use windows_impl::{ensure_path, execute_template, sync_entries};

#[cfg(target_os = "linux")]
pub use linux_impl::{ensure_path, execute_template, sync_entries};

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let unique = format!(
            "quick-command-test-{}-{}-{}",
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
    fn 入口同步会创建并清理过期入口() {
        let bin = temp_dir("entries");
        std::fs::create_dir_all(&bin).expect("create bin");
        let cli = bin.join(cli_file_name());
        std::fs::write(&cli, b"fake cli").expect("write cli");

        let first = vec!["g".to_string(), "x".to_string()];
        sync_entries(&bin, &cli, &first).expect("sync first");
        assert!(bin.join("entries.txt").is_file());

        let second = vec!["g".to_string()];
        sync_entries(&bin, &cli, &second).expect("sync second");
        let manifest = std::fs::read_to_string(bin.join("entries.txt")).expect("read manifest");
        assert_eq!(manifest, "g");

        let _ = std::fs::remove_dir_all(&bin);
    }

    #[test]
    #[allow(non_snake_case)]
    fn 在PATH目录里查找同名可执行文件并跳过自己的bin() {
        let path_dir = temp_dir("path-lookup");
        let own_bin = temp_dir("own-bin");
        std::fs::create_dir_all(&path_dir).expect("create path dir");
        std::fs::create_dir_all(&own_bin).expect("create own bin");

        let file_name = if cfg!(windows) { "tool.exe" } else { "tool" };
        let candidate = path_dir.join(file_name);
        std::fs::write(&candidate, b"x").expect("write candidate");
        std::fs::write(own_bin.join(file_name), b"x").expect("write own entry");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }

        // 只命中 Quick 自己的 bin 目录时不算冲突
        assert_eq!(
            find_executable_in_dirs("tool", [own_bin.clone()], &own_bin),
            None
        );
        // 命中真实 PATH 目录时返回该路径
        assert_eq!(
            find_executable_in_dirs("tool", [path_dir.clone()], &own_bin),
            Some(candidate)
        );
        // 找不到时返回 None
        assert_eq!(
            find_executable_in_dirs("no-such-tool", [path_dir.clone()], &own_bin),
            None
        );

        let _ = std::fs::remove_dir_all(&path_dir);
        let _ = std::fs::remove_dir_all(&own_bin);
    }
}
