# 架构

## 1. 总览

```
┌──────────────────────────── WebView (React 19 + TS) ────────────────────────────┐
│  Launcher  │  Clipboard  │  Settings  │  Screenshot                         │
│                  lib/ipc.ts（唯一 invoke 入口）                                  │
└───────────────────────────────────┬──────────────────────────────────────────────┘
                                    │ Tauri IPC (command / event)
┌───────────────────────────────────┴──────────────────────────────────────────────┐
│ Tauri App (Rust)                                                                  │
│  commands/    参数校验、编排、返回 models                                         │
│  services/    storage · ranking · hotkey · cache(settings/launcher) · tray · index │
│  platform/    input · clipboard · focus · apps · screenshot（唯一 unsafe / Win32 出口） │
└──────────────┬───────────────────┬────────────────────┬──────────────────────────┘
               │                   │                    │
        SQLite (WAL)          blobs/ 文件            Win32 (windows crate)
```

依赖方向严格单向：`commands → services → platform`。

## 2. 进程与线程模型

| 执行体 | 职责 | 约束 |
|---|---|---|
| Tauri 主线程 | 窗口创建、事件循环、托盘 | 禁止阻塞 |
| Tokio runtime | `async` command | 阻塞调用走 `spawn_blocking` |
| 剪贴板监听线程 | 250ms 序列号轮询 → 读取 → 发 channel | 独立 `std::thread`；读取期间不 `await` |
| DB 写线程 | 独占写连接，串行执行写事务 | 通过 `mpsc` 收 `DbWrite` |
| 热键回调 | 收到热键 → `app.emit` / 显示窗口 | 回调内不做重活 |

**原则：一个资源只归一个线程。**

## 3. 窗口与模式

一个浮层窗口（`overlay`）+ 一个设置窗口（`settings`）+ 按需创建的 JSON 详情窗口（`json-detail`）、截图窗口（`screenshot`）与贴图窗口（`pin-<id>`）。

浮层通过 `mode` 状态切换内容：

| mode | 内容 | 触发 |
|---|---|---|
| `launcher` | 启动器 | `Alt+Space` |
| `clipboard` | 剪贴板历史 | `Alt+V` |
| `convert` | 快速转换 | `Alt+Q` |

浮层窗口属性：`decorations=false`、`transparent=true`、`alwaysOnTop=true`、`skipTaskbar=true`、`visible=false`、`resizable=false`。

截图窗口独立于浮层状态机：全屏覆盖鼠标所在显示器（X11 覆盖整个 X screen），背景是冻结画面，不参与浮层的 mode 切换与失焦隐藏。主浮层打开时浮层不隐藏，而是留在冻结画面里、被截图窗口压住，截图结束后再把焦点交还浮层。详见 `docs/design/features/screenshot.md`。

贴图窗口是截图选区的独立置顶窗口（`pin-<id>`），不参与浮层状态机；每张一个 WebView，始终置顶、不进任务栏。截图期间全部隐藏、结束后恢复，详见 `docs/design/features/pin.md`。

## 4. 错误模型

错误定义在 `src-tauri/src/error.rs`（`AppError` enum，`thiserror` 派生）。

- 序列化为 `{ code, message }`：`code` 稳定，`message` 为中文可直接展示
- `code` 格式：`domain.specific_name`，全小写下划线（如 `clipboard.busy`、`hotkey.conflict`）
- `internal` 类错误不暴露细节给前端，只记日志

## 5. 功能设计

| 功能 | 设计文档 |
|------|---------|
| 全局约定 | `docs/design/features/global.md` |
| 启动器 | `docs/design/features/launcher.md` |
| 剪贴板 | `docs/design/features/clipboard.md` |
| 设置 | `docs/design/features/settings.md` |
| 快速转换 | `docs/design/features/convert.md` |
| 终端命令 | `docs/design/features/commands.md` |
| 截图 | `docs/design/features/screenshot.md` |
