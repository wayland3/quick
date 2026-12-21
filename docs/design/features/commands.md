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
- 导入与前端新增校验额外拦截 shell / 解释器名（`sh`、`bash`、`zsh`、`fish`、`dash`、`cmd`、`powershell`、`pwsh`）；已存设置的加载校验不拦截，避免旧配置整体回退默认值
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
- 前端：`commands` 纯函数（规范化、校验、原位替换）与命令页行内新增/编辑/取消/校验提示
- 手动：Windows PowerShell / cmd / Git Bash + Linux bash/zsh；`g p`、`g c`、`g c aaa`、`g m dev`、带空格参数、修改/删除后的入口同步

## 7. 设置页交互

`src/lib/commands.ts` 承载前端纯逻辑：`normalizeCommandName`、`validateCustomCommand(commands, draft, excludeIndex)`、`upsertCustomCommand(commands, draft, index)`。规则与后端 `validate_custom_commands` 一致，仅用于把错误就近展示；最终以后端校验为准。

`CommandsTab` 用单一编辑态 `{ kind: 'new' } | { kind: 'existing'; index } | null` 驱动列表：

- 新增行只存在于本地草稿，点保存才通过 `settings_update` 落库，避免空命令触发的后端校验失败和入口对账
- 编辑在原行内完成，保存即原位替换；不允许两行同时编辑
- 保存要等后端返回：成功才关闭编辑器，失败保留草稿并在该行下方显示后端文案（`updateSetting` 返回 `{ ok, message }`）
- 有请求在途时锁住列表的编辑/删除/新增、行内输入与保存，避免设置异步更新期间按下标寻址的编辑态错位
- 切换到其他行或删除命令会取消当前编辑：草稿不落库，取消是显式的代价最小的取舍
- 每行校验错误显示在该行下方，改草稿时清空；行内保存按钮在名称为空或模板为空时禁用
- 编辑器默认紧凑（模板框 2 行、可向下拖拽拉高），避免进入编辑时把整行撑开
- `Esc` 用窗口级捕获监听取消编辑，不依赖事件冒泡到容器；`isComposing` 期间的 `Esc` 留给输入法，不取消编辑
- 删除失败、达到 50 条上限等列表级错误显示在「新增命令」按钮上方
- 前端校验按后端语义对齐：名称 1–3 个 `[A-Za-z0-9][A-Za-z0-9_-]*` 词、保留名 `quick-cli`、Windows 设备名（CON/PRN/AUX/NUL/COM1-9/LPT1-9）、模板非空且 **UTF-8 字节 ≤ 4096**、不含 `\0`

## 8. 已知边界

- 模板按 POSIX sh 解释；PowerShell 语法需要显式 `powershell -Command`
- Windows 无 Git for Windows / 无 `sh.exe` 时命令不可用，会给出提示
- 手工配置不主动检测与系统命令重名；导入文件会在预览里提示「入口会覆盖系统命令」，需显式勾选确认
- shell alias / function 的优先级高于 PATH；同名时 Quick 入口不会被调用
- 已打开终端不会自动刷新 PATH

## 9. 导入导出（跨设备迁移）

命令是设备无关的配置，但存放在本地 settings JSON 里。跨设备迁移只做**显式文件导入导出**，不引入账号系统：没有服务端、没有自动同步，也不读写剪贴板。这样一次性迁移、备份、分享共用一个通道，危险面最小。

### 9.1 文档格式

```json
{
  "format": "quick.custom-commands",
  "version": 1,
  "exported_at": "2026-12-21T10:30:00+08:00",
  "commands": [{ "name": "g c", "template": "git add . && git commit -m \"${1:-feat}\"" }]
}
```

- `format` 固定为 `quick.custom-commands`，防止把任意 JSON 当命令导入；不匹配直接拒绝。
- `version` 当前为 1；大于 1 视为「文件来自更新版本」，拒绝并提示升级 Quick，不做猜测性解析。
- 只导出 `name` / `template`，不包含热键、TTL、开机自启等设备本地设置。
- 导出为 UTF-8、无 BOM、两空格缩进、末尾换行，方便进 Git 看 diff；读取时容忍 BOM（Windows 记事本）。
- 未知字段忽略，保持向前兼容。

### 9.2 解析与整包拒绝

`services/commands_io.rs` 只放文档逻辑与文件读写，不碰设置库：

- `encode_export(&[CustomCommand]) -> Result<String, String>`（时间戳在函数内生成）
- `parse_import(text) -> Result<ImportDocument, String>`
- `read_import_file` / `write_export_file`

失败分两层：

1. **致命错误**（`Err`）：不是 JSON、`format` 不符、`version` 不支持或缺失、`commands` 缺失/不是数组、文件非 UTF-8/UTF-16、超过 1MB。前端直接展示错误，现有命令不变。
2. **条目问题**（`Ok` 但 `issues` 非空）：逐条检查名称/模板，以及文件内重名、首词大小写、超过上限。前端展示完整问题清单并禁用确认。

**整包拒绝**：`issues` 非空时一条都不导入。理由是可预期：用户不会误以为「全导入了」而实际少两条；也避免半份命令进入设置触发入口与 PATH 对账。

校验复用 `command_macros` 的规则：

- 单条：先用单元素列表调用 `validate_custom_commands`（名称规则、保留名、空模板、4096 字节上限、`\0`），错误带「第 N 条」序号。
- 列表级：自己遍历收集全部重名与首词大小写冲突，并检查 50 条上限，而不是只报第一条；最后再调用一次 `validate_custom_commands` 兜底，防止规则漂移。
- 名称在通过单条校验后折叠词间空白（`g   c` → `g c`），与设置页保存后的形态一致。

### 9.3 文件读写

命令层（`commands/settings.rs`）负责 IO，沿用截图「另存为」的模式：前端用 `@tauri-apps/plugin-dialog` 选路径，后端只拿到路径后读写文件。

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `commands_export` | `path` | - | 直接读数据库设置（可失败），序列化后写文件 |
| `commands_import_read` | `path` | `{ commands, issues, shadowed }` | 读文件、解析、校验、探测入口冲突；**不落库** |

- 导出不接收前端传来的命令列表，避免把界面上的过期草稿写进文件；也不能用 `SettingsCache`（它在读库失败时静默回退默认值，会让用户误以为备份成功）。走 `try_load_settings()`，失败返回 `commands.export_failed`。
- 读文件先读字节再按实际长度校验 1MB，避免 metadata 与内容之间的 TOCTOU；检测到 UTF-16 BOM 时提示另存为 UTF-8；Unix 下导出文件按 `0600` 创建（模板可能含 token）。
- 错误码：`commands.export_failed` / `commands.import_failed`，前端 `ipc.ts` 直接透传后端 message（含具体原因），不落入「操作失败」泛化提示。
- 导入真正落库走现有 `settings_update`（patch `custom_commands`），复用事务合并、`Settings::validate`、`SettingsCache`、`settings://changed`、入口与 PATH 对账；不新增写入路径。
- `settings_update` 返回成功只代表设置已落库；入口/PATH 对账失败通过 `settings://changed.errors` 横幅提示，不回滚设置，下次启动 reconcile 会自愈。

### 9.4 合并策略

合并是前端纯函数（`src/lib/commands.ts`），最终仍由后端 `settings_update` 全量校验。名称键 = `trim` + 词间空白折叠 + 小写，与现有重名判定一致。

| 策略 | 同名且模板不同 | 同名且模板相同 | 本地没有 | 本地独有 |
|---|---|---|---|---|
| `keepLocal`（默认） | 保留本地 | 不动 | 追加 | 保留 |
| `overwrite` | 用导入内容原位替换 | 不动 | 追加 | 保留 |
| `replaceAll` | 以导入列表为准（保持文件顺序） | 同左 | 同左 | 删除 |

「仅新增」与「合并保留本地」对同名冲突的处理完全一致，不拆成两个选项；增加 `replaceAll` 覆盖「文件就是唯一来源」的迁移场景。空文件不提供确认（避免误清空全部命令），需要清空时逐条删除。

合并结果会再用 `validateCustomCommandList` 跑一次整表校验（50 条上限、与本地命令的首词大小写冲突等），有问题就地提示并禁用确认，而不是等后端整包打回。

### 9.5 设置页交互

命令页顶部加「导入 / 导出」一行：

- 导出：保存对话框默认 `quick-commands-YYYYMMDD.json`，确认后调用 `commands_export`；当前没有命令时按钮禁用，避免产出一份空备份。
- 导入：打开对话框选文件 → `commands_import_read` → 弹层预览。
- 预览弹层逐条展示名称、模板全文与状态（新增 / 覆盖 / 保留本地 / 无变化 / 替换），展示合并后总数，可切换策略实时重算。
- 有 `issues` 时只展示问题清单，确认按钮禁用；用户修好文件后重新选择。
- 确认前重新 `settings_get`，用最新本地列表合并，避免弹层停留期间设置被其他路径改动。
- 确认后调用 `onUpdate('custom_commands', merged)`，成功才关闭弹层；失败保留弹层并显示后端文案。
- 编辑行未保存时禁用导入导出，避免替换列表丢失草稿。
- 弹层固定警告：「命令会在终端执行任意 shell 代码，只导入你信任的文件」。导入不做自动执行，也不在启动时自动读取任何外部文件。

### 9.6 安全与隐私

- 模板是用户可执行代码：导入必须经过预览与显式确认，绝不静默落库或自动生成入口。
- **入口名抢占**：bin 目录在 PATH 最前，命令首词会覆盖系统同名可执行文件。导入前在 PATH 中探测（跳过 Quick 自己的 bin 目录），命中的入口在预览里列出「token → 实际路径」，必须勾选「我知道这些入口会优先于系统命令」才能确认。本地已有同名入口属于用户现状，不重复提醒。
- shell / 解释器名（`sh`、`bash`、`cmd`、`powershell` 等）在导入解析与前端新增/改名时拦截；设置加载校验与「编辑已有同名命令」不拦截，避免旧版本已配置的同类命令导致整份设置回退默认值或无法保存。Windows 上 `sh` 入口还会让 `find_sh()` 找到自己造成递归。
- 文件是明文，可能含 token / 内部地址；不加密、不上传，由用户自行保管。
- 没有账号系统，也就没有「账号被撞库 → 所有设备执行任意命令」的链路。

### 9.7 测试

- Rust：导出/解析往返、BOM、非 JSON、`format` 不符、版本更高/缺失、条目字段缺失、空模板、非法名称、保留 shell 名、文件内重名、首词大小写冲突、超过 50 条、未知字段忽略、名称空白折叠、UTF-16/非 UTF-8/超大文件、PATH 探测跳过自身 bin、入口冲突去重与跳过本地已有入口。
- 前端：三种策略的合并表驱动测试（新增/冲突/相同/顺序/不改入参/空列表）、整表校验（含与本地首词大小写冲突）、旧配置保留 shell 名不阻塞导入、预览状态、超限禁用、入口冲突勾选、取消不写库、后端失败保留弹层。
- 手测：Win 导出 → 空数据目录导入 → `g p` 可执行；同文件二次导入无变化；覆盖/替换全部；非法/超大/UTF-16 文件；50 条上限；入口覆盖系统命令时的确认；Linux 导入 Windows 导出的文件。