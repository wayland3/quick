# 终端命令 — 设计

对应产品文档：`docs/product/features/commands.md`

## 1. 数据模型

命令列表存放在设置 JSON 的单字段里，不新增数据库表：

```rust
pub struct CustomCommand {
    pub name: String,    // 如 "g c"
    pub template: String, // POSIX sh 模板
}

pub struct Settings {
    // ...
    #[serde(default)]
    pub custom_commands: Vec<CustomCommand>,
}
```

`Settings` 已有 `#[serde(default)]`，旧 JSON 自动补空数组，无需迁移。

校验集中在 `command_macros::validate_custom_commands`，由 `Settings::validate` 调用：

- 名称拆成 1–3 个 token，每个 token 只允许 `[A-Za-z0-9][A-Za-z0-9_-]*`
- 忽略大小写去重；保留 `quick-cli` 与 Windows 设备名
- 最多 50 条，模板非空且 ≤4096 字符
- 名称与模板纯数据校验，不做 PATH 冲突检测

## 2. 名称匹配

`command_macros::match_custom_command` 是主程序与 `quick-cli` 共用的纯函数：

- 入口 token + 额外参数构成 invocation，如 `["g", "c", "aaa"]`
- 遍历所有命令，找出 token 序列是 invocation 前缀的最长匹配
- 返回命令与已消费 token 数，剩余部分作为 sh 位置参数

因此 `g p`、`g c` 共用一个 `g` 入口；`g c aaa` 命中 `g c`，`aaa` 进入 `$1`。匹配忽略大小写。

## 3. 入口与 PATH

`services/custom_commands.rs::reconcile` 在设置变更与启动时执行：

1. 把随应用分发的 `quick-cli` 复制到 `<数据目录>/bin/quick-cli(.exe)`
2. 按命令首 token 去重生成入口：
   - Windows：优先硬链接 `g.exe` → `quick-cli.exe`；失败回退轻量 `.cmd`，只传 `--as g` 与参数
   - Linux：符号链接 `g` → `quick-cli`
3. 用 `bin/entries.txt` 记录已生成入口，删除不再需要的入口
4. 把 `<数据目录>/bin` 加入当前用户 PATH

入口只包含名称，不包含模板；修改模板不需要重建入口。

### PATH

- Windows：写入 `HKCU\Environment\Path`，保留原值类型（`REG_SZ` / `REG_EXPAND_SZ`），并广播 `WM_SETTINGCHANGE`。读取失败时不覆盖原 PATH。
- Linux：向当前 shell 的 rc 文件（`.zshrc` / `.bashrc` / `.profile`）写入带 `>>> quick commands >>>` 标记的幂等 PATH 块。
- `ensure_path` 返回本次是否真正新增了 PATH（`true` = 写入成功且原先不存在）；`reconcile` 通过 `SyncOutcome.path_added` 向上传递。
- 设置保存时若 `path_added == true`，`apply_side_effects` 把「请重新打开 cmd / 终端」写入 `settings://changed.notices`，设置页和主窗口提醒用户；之后修改模板/入口不会重复提示。
- 启动对账新增 PATH 时只记日志，不强行弹窗（页面不可见）；已打开的终端不会被 retroactively 修改，需要重开或 source。
- PATH 配置失败不回滚设置保存：设置已合法落库，错误通过 `settings://changed.errors` 提示。
- 已生成入口的新增/删除对已打开终端立即生效（只要其 PATH 已包含 bin 目录）；只有首次新增 PATH 才需要重开终端。

## 4. quick-cli

`quick-cli` 是独立 console bin（`src/bin/quick_cli.rs` + `src/cli.rs`），由 Tauri 作为附加 bin 随包分发，并复制到数据目录的 bin 目录，避免升级后入口断链。

执行流程：

1. 解析 `argv[0]` 文件名为入口名；`.cmd` 回退路径使用 `--as <name>`
2. 读 `<数据目录>/quick.db` 的 settings JSON（只读、5s busy_timeout）
3. 最长前缀匹配；无命中时列出同入口下的可用命令
4. 调用 `platform::commands::execute_template`：
   - Windows 查找 `sh.exe`：`QUICK_SH` → `SHELL` → PATH → Git 安装目录
   - Linux 使用 `/bin/sh`
   - `sh -c <template> quick <额外参数...>`，继承 stdin/stdout/stderr、cwd、环境变量
   - 等待结束，返回子进程退出码
5. 启动失败 / 未找到命令输出中文错误到 stderr，返回非零退出码

主程序不参与执行；Quick 未运行也能用。

## 5. 构建与打包

- `Cargo.toml` 新增 `quick-cli` bin target，并设置 `default-run = "quick"` 指定主程序
- `scripts/prepare-cli.mjs` 只负责 `cargo build --bin quick-cli`
- 不配置 `bundle.externalBin`：Tauri 会自动把 Cargo 附加 bin 打进 MSI/NSIS；同时配置 externalBin 会让同一个 `quick-cli.exe` 注册两个 MSI 组件（ICE30）导致打包失败
- `beforeDevCommand` / `beforeBuildCommand` 调用 prepare-cli；开发时 CLI 与 `quick.exe` 同在 target 目录，启动可找到

## 6. 测试

- `command_macros`：名称校验、最长前缀、参数切分、大小写
- `platform::commands`：入口创建与过期清理
- `cli`：`argv[0]` 与 `--as` 解析
- 前端：命令页添加、名称规范化、保存 payload
- 手动：Windows PowerShell / cmd / Git Bash + Linux bash/zsh；`g p`、`g c`、`g c aaa`、`g m dev`、带空格参数、修改/删除后的入口同步

## 7. 已知边界

- 模板按 POSIX sh 解释；PowerShell 语法需要显式 `powershell -Command`
- Windows 无 Git for Windows / 无 `sh.exe` 时命令不可用，会给出提示
- 不主动检测与系统命令重名；用户配置时自行避免覆盖已有命令
- shell alias / function 的优先级高于 PATH；同名时 Quick 入口不会被调用
- 已打开终端不会自动刷新 PATH