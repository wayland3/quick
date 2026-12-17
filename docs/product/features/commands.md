# 终端命令

在设置页配置命令名和 shell 模板，之后在终端里直接输入命令名执行。Quick 不展示执行结果、不弹新窗口，输出与交互都留在当前终端。

## 配置

设置 → 命令，每条包含：

| 字段 | 说明 |
|---|---|
| 名称 | 终端里输入的名称，可含子命令，如 `g c` |
| 执行内容 | 由 POSIX `sh` 执行的命令模板 |

示例：

| 名称 | 执行内容 |
|---|---|
| `g c` | `git add . && git commit -m "${1:-feat}"` |
| `g p` | `git add . && git commit -m "${1:-feat}" && git push` |
| `g m` | `git fetch origin "$1" && git merge --no-edit FETCH_HEAD` |

保存后 Quick 会自动：

- 把专用目录加入当前用户 PATH
- 按名称的第一个 token 生成终端入口（`g p`、`g c` 共用一个 `g` 入口）
- 修改、重命名或删除后同步更新入口

只有首次把专用目录写入 PATH 时，设置页会提示重新打开 cmd / 终端（已打开的终端环境变量不会自动刷新）；之后增删改命令立即生效，无需重启终端。Linux 下如未新开终端，也可重新 `source` shell 配置。

## 执行语义

- `g c` → 没有参数时使用模板里的默认值 `feat`
- `g c 'aaa'` / `g c aaa` → 额外参数作为 `$1` 传入，执行 `git add . && git commit -m 'aaa'`
- `g p` → 默认提交 `feat` 并 push；`g p 'aaa'` 使用 `aaa` 作为提交信息
- `g m dev` → 拉取 `origin/dev` 并合并到当前分支
- 支持 `$1`、`$2`、`$@`、`${1:-默认值}` 等 sh 位置参数
- 在当前终端的工作目录执行，继承环境变量和标准输入输出
- 命令结束后把退出码返回给 shell
- 同一入口下按最长名称匹配：同时存在 `g` 与 `g c` 时，输入 `g c` 优先命中 `g c`

## 平台与依赖

- Windows：使用 Git for Windows 自带的 `sh.exe` 执行模板；未找到时在终端和设置页给出提示
- Linux：使用 `/bin/sh`
- Windows 下无论从 PowerShell、cmd 还是 Git Bash 输入，模板都由同一个 `sh` 子进程执行
- Quick 主程序不需要一直运行：`quick-cli` 直接读取设置库

## 边界

- 模板是用户自己配置的命令，Quick 不做二次确认，也不会分析命令是否危险
- 不解析 shell 以外的语法；需要 PowerShell 语法时，请显式把 `powershell` / `pwsh` 作为命令写进模板
- 启动器的 `>` 命令模式不展示、不执行这些自定义命令
- 命令名限制为 1–3 个由字母、数字、`_`、`-` 组成的词；最多 50 条
- 首次使用或升级后需要新开终端，确保 PATH 与入口生效
- 如果 shell 里已有同名 alias 或 function，它会优先于 PATH 中的 Quick 入口；需要先删除/改名，或换一个命令名

## 验收

- `g p` 在当前仓库执行 add / commit / push
- `g c` 使用默认 message `feat`
- `g c 'aaa'` 与 `g c aaa` 使用 `aaa`
- `g m dev` 拉取 `origin/dev` 并合并到当前分支
- 参数包含空格时（如 `g c "fix: 登录"`）完整传入
- 修改、重命名、删除命令后入口同步；启动器 `>` 不出现自定义命令
- `npm run verify` 全绿