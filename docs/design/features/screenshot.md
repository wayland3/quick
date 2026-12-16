# 截图 — 设计

对应产品文档：`docs/product/features/screenshot.md`

## 1. 模块划分

```
commands/screenshot.rs              参数校验、IPC
services/screenshot.rs              状态机、内存图像、窗口生命周期、写剪贴板/文件
platform/screenshot.rs              屏幕像素采集（Windows GDI / Linux X11）
platform/focus.rs                   cursor_monitor_rect()：光标所在显示器的完整矩形
src/windows/ScreenshotOverlay.tsx   选区、标注、导出
src/lib/screenshot.ts               选区/坐标/文件名的纯函数
```

依赖方向：`commands → services → platform`。

新窗口 label：`screenshot`。不复用 `overlay`（640×480、阴影留白、失焦隐藏、mode 状态都不适合全屏选区）。

## 2. 窗口

- 首次截图时创建，之后保留隐藏；避免每次重建 WebView 的延迟。
- 定位与铺满统一用 `window.set_fullscreen_on_monitor(PhysicalPosition::new(monitor.x, monitor.y))`。
  - 不用「`set_position` + `set_fullscreen(true)`」：窗口已全屏时 `set_position` 不保证换屏，换到分辨率不同的显示器会出现覆盖溢出或露出任务栏，选区与冻结画面错位。
  - 每次截图都重新调用，窗口保持全屏状态；关闭只 `hide()`，不回退全屏。
- 采集与覆盖都用显示器的**完整矩形**（`rcMonitor`，含任务栏 / X11 面板）。
- 属性：`decorations(false)`、`always_on_top(true)`、`skip_taskbar(true)`、`shadow(false)`、`visible(false)`、`resizable(false)`。
- 窗口与页面根背景固定 `#000`：`ui_ready` 超时兜底显示时不会白屏。
- 不需要透明窗口：背景直接铺冻结画面。
- 不进 `OverlayManager`；新增 `ScreenshotManager`，内部 `Mutex` 串行化状态。
- 不接入现有失焦隐藏逻辑（`on_window_event` 只匹配 `overlay` / `json-detail`）。

### 坐标与缩放

- 后端只提供**物理像素**宽高，不提供 `scale`。Linux 的 `MonitorInfo.scale_factor` 是按物理尺寸估算的（1080p 15.6" 约 1.48），与 WebView 的 `devicePixelRatio`（GDK_SCALE，通常 1 或 2）无关，用它会裁错约 48%。
- 前端只信 `window.devicePixelRatio`：
  - 冻结图 `<img>` 的 CSS 尺寸固定为 `width / dpr × height / dpr`，与 `100vw/100vh` 无关，保证 1 CSS px 恰好映射到 `dpr` 设备像素。
  - 拖动选区、标注坐标都用 CSS px（相对画面原点）。
- 导出裁剪契约定为整数边界，避免 1.5 倍缩放下半像素错位：
  ```
  start = round(x · dpr)
  end   = round((x + w) · dpr)
  size  = end − start
  ```
- 导出前校验 `|innerWidth · dpr − width| ≤ 1`（高度同理）。不等说明显示缩放或窗口尺寸在截图期间变化，提示「显示设置已变化，请重新截图」，不导出错位图。
- `toCropRect(selection, dpr, width, height)` 先写测试（dpr 1 / 1.5 / 2，含奇数坐标），实现按契约来。

### 生命周期

- `Focused(false)` 按取消处理：延迟约 150ms 再确认失焦，仍在截图窗口外则关闭，避免全屏窗口抢不到键盘后卡死。
- 保存对话框打开期间通过 `screenshot_set_modal(true/false)` 暂停失焦取消，避免选路径时把标注丢掉。
- `CloseRequested`（Alt+F4 / WM 关闭）按取消处理：阻止默认关闭，清空状态并隐藏窗口。
- 截图进行中 `ScreenshotManager.active = true`：
  - 其他全局热键（含截图热键本身）直接忽略；
  - `OverlayManager::show_inner` 直接返回，避免浮层叠在冻结画面上；
  - 单实例回调同样忽略。
- 截图前若主浮层可见：用新增的 `HideReason::Screenshot` 隐藏——立即隐藏、状态直接回 `Hidden`、**不**恢复焦点（`hide` 的恢复线程会与截图窗口抢前台）。恢复目标在隐藏**之前**取：浮层可见用 `overlay.prev_window()`，否则 `capture_foreground()` 并过滤本进程。

## 3. 平台采集

### 通用接口

```rust
pub struct MonitorRect { pub x: i32, pub y: i32, pub width: u32, pub height: u32 }
pub struct CapturedImage { pub width: u32, pub height: u32, pub rgba: Vec<u8> }

pub fn cursor_monitor_rect() -> Result<MonitorRect, AppError>;
pub fn capture(rect: &MonitorRect) -> Result<CapturedImage, AppError>;
```

### Windows

- `platform/focus.rs::cursor_monitor_rect_windows()`：`GetCursorPos` → `MonitorFromPoint(MONITOR_DEFAULTTONEAREST)` → `GetMonitorInfoW` 的 `rcMonitor`。
- 采集：
  - `GetDC(None)` → `CreateCompatibleDC` → `CreateDIBSection`（32bpp、负高度 top-down）→ `SelectObject` → `BitBlt(SRCCOPY | CAPTUREBLT)`。
  - 直接用 DIB 内存，不再 `CreateCompatibleBitmap` + `GetDIBits`（后者要求位图未被选入 DC，容易漏）。
  - BGRA → RGBA；alpha 统一 `0xFF`。
- RAII：DC / bitmap 用带 `Drop` 的 guard 释放；`ReleaseDC(None, dc)` 必须与 `GetDC` 同线程。
- 失败 `GetLastError` 只进日志，用户看到中文提示。
- 采集放在专用线程，禁止在 async 上下文直接执行。

### Linux X11

- 依赖写法：`x11rb = { version = "0.13", features = ["image", "randr"] }`。
  （`x11-clipboard` 只给 x11rb 开了 `xfixes`，不加 feature 时 `x11rb::image` 与 `randr_get_monitors` 不存在。）
- 检测到 `WAYLAND_DISPLAY` 且无可用 X11 时返回 `AppError::ScreenshotUnsupported`，提示切换 X11 或使用系统截图工具。不要截 XWayland root（通常黑屏）。
- `cursor_monitor_rect_linux()`：
  - `conn.query_pointer(root)` 取光标；
  - RandR `randr_get_monitors(root, true)`，找包含光标的 `MonitorInfo`；
  - RandR 不可用或没有命中时回退整个 X screen。
- 采集：`x11rb::image::Image::get(&conn, root, x, y, width, height)`。
  - `x/y` 是 `i16`，宽高是 `u16`，调用前 `try_into` 并检查范围。
  - 像素按 `PixelLayout::from_visual_type` 解包，`decode` 返回 16 位分量，取高 8 位（`>> 8`）。
  - 行跨度用 `image.stride()`，不要假设 `width × 4`。
- 像素解包抽成只吃 `&[u8] / stride / layout` 的纯函数，便于用合成数据单测。

## 4. 图像传输

- 后端采集 → PNG 编码 → base64 存在内存状态；前端用 `data:image/png;base64,...` 加载。
- 不用 asset 协议：虽然 Tauri 2.12 的 asset 协议已带 `Access-Control-Allow-Origin`，但还需要临时文件、`assetProtocol.scope` 和清理逻辑；data URL 无磁盘、无 scope，且始终同源，canvas 不会被污染。
- 自定义 scheme + `fetch`/`Blob` 能省 base64，但需要额外注册协议并处理各平台 URL 形式，v1 不做。
- 上限：单张 PNG 超过 32MB 时返回 `screenshot.too_large`，不进入 IPC。
- 不做临时文件：取消/关闭只清内存。代价是截图期间多一份 base64 内存（4K 约 3–11MB），窗口关闭即释放。

## 5. IPC

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `screenshot_payload` | `shot_id` | `{ shot_id, png_base64, width, height }` | 截图窗口按 shot_id 拉取图像 |
| `screenshot_ui_ready` | `shot_id` | - | 图像解码完成后通知后端显示窗口 |
| `screenshot_copy` | `shot_id`, `png_base64` | - | 写剪贴板，成功后关闭窗口 |
| `screenshot_save` | `shot_id`, `png_base64`, `path` | - | 写文件，成功后关闭窗口 |
| `screenshot_cancel` | `shot_id` | - | 关闭窗口并清空内存 |
| `screenshot_set_modal` | `active` | - | 保存对话框期间暂停失焦取消 |

- 事件 `screenshot://armed({ shot_id })` 只发给 `screenshot` 窗口（`emit_to`），不广播大图。
- 窗口首次创建可能错过事件：挂载后主动调 `screenshot_payload` 拉当前图；`shot_id` 不匹配返回 `None`，前端忽略。
- 所有命令都校验 `shot_id`，过期请求直接拒绝，避免延迟到达的 copy/save 作用到下一次截图。
- 失败不关闭窗口，前端保留现场并提示重试。
- 复制失败（剪贴板被占用）沿用 `clipboard.busy` 文案。
- 保存对话框由前端 `@tauri-apps/plugin-dialog` 的 `save()` 选择路径，再调用 `screenshot_save`。
- `screenshot_copy` / `screenshot_save` 的 base64 解码、剪贴板与文件 IO 放 `spawn_blocking`。

### 二进制传输

前端 `canvas.toDataURL('image/png')` 得到 base64，后端用 `base64` crate 解码。4K PNG 通常 2–8MB，base64 后 3–11MB，v1 可接受；后续可改为自定义协议或分块传输。

## 6. 热键接入

- 新增 `HotkeyAction::Screenshot`，默认 `Alt+A`。
- 动作→设置字段的映射现在硬编码在 6 处，统一改成一张动作表：
  - `services/hotkey.rs`：`HotkeyAction::as_str` / 派发；
  - `services/settings_cache.rs::update_hotkey`；
  - `commands/settings.rs::apply_side_effects`；
  - `commands/mod.rs::persist_hotkey_setting`；
  - `lib.rs::register_startup_hotkeys`；
  - `src/lib/ipc.ts` 与 `HotkeyRecorder` 的 action 联合类型。
- 热键回调顺序：暂停检查 → **截图活跃检查（所有动作早退）** → Screenshot 分支（专用线程，不取 `SelectionPermit`）→ 其余动作取 `SelectionPermit`。
  - `SelectionPermit` 目前在 action 匹配之前获取，Screenshot 分支必须放在它前面，否则会模拟 `Ctrl+C` 污染剪贴板。
- `Settings.screenshot_hotkey` 带 serde 默认值，旧 JSON 不需要迁移；`Settings::validate` 校验 4 个热键互不重复。
- 设置页 `HotkeyRecorder` 的 action 联合类型加入 `screenshot`，新增一行「截图」。
- `capabilities/default.json`：`windows` 加入 `screenshot`；若使用对话框插件，加 `dialog:default` 并在 `lib.rs` 注册 `tauri_plugin_dialog::init()`。

## 7. 标注模型

```ts
type Point = { x: number; y: number };

type Shape =
  | { id: string; kind: 'rect'; x: number; y: number; w: number; h: number; color: string; width: number }
  | { id: string; kind: 'ellipse'; x: number; y: number; w: number; h: number; color: string; width: number }
  | { id: string; kind: 'arrow'; x1: number; y1: number; x2: number; y2: number; color: string; width: number }
  | { id: string; kind: 'pen'; points: Point[]; color: string; width: number }
  | { id: string; kind: 'text'; x: number; y: number; text: string; color: string; fontSize: number }
  | { id: string; kind: 'mosaic'; cells: Array<{ x: number; y: number; size: number }> };
```

- 坐标统一用相对画面原点的 **CSS px**。
- 撤销/重做：`shapes` + `redoStack`，上限 50。
- 渲染：底层 `<img>` + 上层 `<canvas>`；每次变更全量重绘，绘制前按当前选区裁剪。
- 导出：离屏 canvas 尺寸为裁剪后的**物理像素**；底图按物理像素 1:1 绘制；标注坐标、线宽、字号乘以 `dpr`。
- 马赛克：先把底图缩到 `1/块大小`，再以 `imageSmoothingEnabled=false` 放大，按 `cells` 裁剪绘制。
- 文字导出时按 `fontSize × dpr` 重绘，避免高 DPI 模糊。

## 8. 选区

纯函数放 `src/lib/screenshot.ts`，便于单测：

- `normalizeSelection(start, end, bounds)`：任意方向拖拽 → 正矩形，夹取到画面内。
- `resizeSelection(selection, handle, delta, bounds, minSize)`：8 个把手，最小 8×8。
- `moveSelection(selection, delta, bounds)`：移动时整体夹取。
- `toCropRect(selection, dpr, imageSize)`：按 §2 的取整契约换算。
- `toolbarPosition(selection, viewport, toolbarSize)`：优先选区下方，放不下放上方，再不行放选区内底部。
- `defaultFileName(now)`：`Quick-YYYYMMDD-HHmmss.png`。

锁定规则：

- `locked = shapes.length > 0 || 文字编辑中`；撤销到空栈后自动解锁。
- 已锁定且当前是标注工具时，选区外的按下忽略。
- 只有选择态才允许重新框选；「清空旧标注 + 新选区」作为一步进撤销栈。
- 右键 `preventDefault` 掉 WebView 默认菜单。

## 9. 状态机

```
Idle → Capturing → Selecting → Closing → Idle
```

- `Capturing`：截图活跃置位 → 若浮层可见先取恢复目标并用 `HideReason::Screenshot` 立即隐藏 → 等待 80ms → 采集 → 编码 PNG → 存内存 → 创建/复用窗口 → `set_fullscreen_on_monitor` → `emit_to("screenshot", "screenshot://armed", { shot_id })` → 等 `ui_ready(shot_id)` 或 500ms → 显示并聚焦。
- `Selecting`：前端交互；后端不主动隐藏窗口。
- `Closing`：隐藏窗口 → 清空内存 → 截图活跃复位 → 尽力恢复截图前的前台窗口。
- 采集/选择期间重复按热键：忽略（不重启）。
- `ui_ready` 在前端 `img.decode()` 完成后发送；超时 500ms 仍显示窗口，避免采集成功但窗口不出现。

状态机判断抽成纯函数（`advance(state, event) -> (state, actions)`），表驱动测试覆盖：重复热键、Capturing 期间 cancel、`ui_ready` 过期/超时、copy 失败停在 Selecting、CloseRequested、过期 `shot_id`。

## 10. 错误处理

| 场景 | 行为 |
|---|---|
| 采集失败 | `AppError::ScreenshotCapture`；截图活跃复位，发系统通知 + 日志 |
| Wayland | `AppError::ScreenshotUnsupported`；通知提示切换 X11 |
| 窗口创建失败 | 日志 + 系统通知，截图活跃复位 |
| PNG 过大 | `AppError::ScreenshotTooLarge`；不进入 IPC |
| 剪贴板占用 | 保留截图窗口，toast「剪贴板暂时被占用，请稍后重试」 |
| 保存失败 | 保留截图窗口，toast 说明失败原因 |
| 保存路径非法 | 前端对话框拦截；后端再校验一次非空 |

新增错误码：`screenshot.capture_failed`、`screenshot.unsupported`、`screenshot.too_large`、`screenshot.save_failed`。

## 11. 性能

- 采集目标 <50ms（4K），PNG 编码 <150ms，热键到冻结画面 <250ms。
- 采集与编码走专用线程，不占用 Tauri 主线程和 Tokio worker。
- 前端用 data URL 加载，无磁盘 IO；截图窗口关闭即释放图像内存。
- 导出只在用户确认时执行；`toDataURL` 同步阻塞约 100ms，可接受。

## 12. 测试

### Rust

- `bgra_to_rgba` 正常/边界（长度不符）。
- X11 像素解包（合成 mask / stride 数据）。
- base64 解码正常/非法输入、体积上限。
- 显示器完整矩形与工作区的区分（含任务栏）。
- 状态机纯函数表驱动。

### 前端

- 选区归一化、夹取、最小尺寸。
- CSS ↔ 物理坐标换算（dpr 1 / 1.5 / 2，奇数坐标）。
- 工具栏位置夹取。
- 撤销/重做栈。
- 文件名格式。
- 键盘：Esc、Enter、Ctrl+C、Ctrl+S、Ctrl+Z、工具切换；输入法组合期间不响应。

### 手测

- Windows 11：100% / 150% / 200%，单屏与双屏。
- **A 屏（2560×1440@150%）截图 → Esc → 光标移到 B 屏（1920×1080@100%）再截图**，覆盖完整、无任务栏残留。
- 混合 DPI 交替截图，核对选区边缘与导出 PNG 像素一致。
- 浮层打开时按截图热键，Esc 后焦点回原窗口。
- 选区中 Alt+Tab、按 `Alt+Q`、点托盘，确认不会叠加浮层或卡死。
- 记事本、Chrome、VS Code 截图复制/保存；管理员窗口。
- Linux X11：GNOME / KDE，单屏与双屏。
- Wayland：确认给出明确提示，不崩溃。

## 13. 依赖

| 依赖 | 理由 |
|---|---|
| `x11rb = { version = "0.13", features = ["image", "randr"] }` | X11 `GetImage`、RandR 显示器枚举；已在 Cargo.lock 中 |
| `base64 = "0.23"` | 复用锁文件里已有的 0.23.1，不新增版本 |
| `tauri-plugin-dialog = "2"` + `@tauri-apps/plugin-dialog` | 另存为对话框（T-701c 引入；需网络安装） |
| 无新增 `windows` crate feature | 现有 GDI / HiDpi / WindowsAndMessaging 已覆盖 |

## 14. 后置

Wayland portal、macOS、贴图、OCR、窗口自动识别、滚动截图、Windows 跨屏选区、橡皮擦/高亮笔、工具栏拖动、自定义协议传输、asset + `crossOrigin` 方案。
