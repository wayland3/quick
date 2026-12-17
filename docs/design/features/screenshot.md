# 截图 — 设计

对应产品文档：`docs/product/features/screenshot.md`

## 1. 模块划分

```
commands/screenshot.rs              参数校验、IPC
services/screenshot/mod.rs          管理器：内存图像、窗口生命周期、写剪贴板/文件
services/screenshot/state.rs        纯状态机（advance + 表驱动测试）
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

- 后端只提供**物理像素**宽高，不提供 `scale`。
- 前端用「物理像素 / 实际渲染尺寸」换算，不依赖 `devicePixelRatio`：
  - 冻结图 `<img>` 铺满视口（`inset-0 h-full w-full`），选区与标注都用相对画面原点的 CSS px。
  - `scaleX = image.width / img.clientWidth`、`scaleY = image.height / img.clientHeight`：取实际布局尺寸，避免 `viewport` state 落后一帧；150% 缩放下 `innerWidth` 取整到 1707 也不会累积误差。
  - 预览是把物理像素图铺到 CSS 视口上，导出按同一比例反算，所以「所见即所得」，不依赖 WebView 的 dpr 是否等于系统缩放。
- 导出裁剪契约为整数边界，避免 1.5 倍缩放下半像素错位：
  ```
  start = round(x · scale)
  end   = round((x + w) · scale)
  size  = end − start
  ```
- 不做 `|innerWidth · dpr − width| ≤ 1` 校验：换算比例直接来自渲染尺寸，再叠一层 dpr 校验只会在 150%（`1707 × 1.5 = 2560.5`）下误报。
- `toCropRect(selection, scaleX, scaleY, image)` 先写测试（scale 1 / 1.5 / 2，含奇数坐标）。

### 生命周期

- `Focused(false)` 按取消处理：延迟约 150ms 再确认失焦，仍在截图窗口外则关闭，避免全屏窗口抢不到键盘后卡死。
- 保存对话框打开期间通过 `screenshot_set_modal(true/false)` 暂停失焦取消，避免选路径时把标注丢掉。打开时同时把截图窗口的 `always_on_top` 临时降级：原生对话框不是置顶窗口，不降级会被全屏置顶窗口盖住并变成「看不见的模态」；关闭后恢复置顶并把焦点还给截图窗口。
- `CloseRequested`（Alt+F4 / WM 关闭）按取消处理：阻止默认关闭，清空状态并隐藏窗口。
- 截图进行中 `ScreenshotManager.active = true`：
  - 其他全局热键（含截图热键本身）直接忽略；
  - `OverlayManager::show_inner` 直接返回，避免浮层叠在冻结画面上；
  - 单实例回调同样忽略。
- 截图前若主浮层可见：用新增的 `HideReason::Screenshot` 隐藏——立即隐藏、状态直接回 `Hidden`、**不**恢复焦点（`hide` 的恢复线程会与截图窗口抢前台）。恢复目标在隐藏**之前**取：浮层可见用 `overlay.prev_window()`，否则 `capture_foreground()` 并排除本进程的 `overlay` / `screenshot` 窗口（Windows 按 hwnd 精确排除，设置窗口仍可作为恢复目标；Linux 拿不到 XID，按进程过滤，设置窗口不会成为恢复目标——已知限制）。
- Wayland：`begin` 在连 X11 之前先判 `platform::screenshot::is_unsupported_session()`，直接返回 `ScreenshotUnsupported`；否则纯 Wayland 会先报「X11 connect failed」的内部错误，用户看不到「切换 X11」的提示。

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
- `capabilities/default.json`：`windows` 加入 `screenshot`，权限加 `dialog:default`；`lib.rs` 注册 `tauri_plugin_dialog::init()`（另存为对话框）。

## 7. 标注模型

```ts
type Point = { x: number; y: number };

type Shape =
  | { id: string; kind: 'rect'; x: number; y: number; w: number; h: number; color: string; width: number }
  | { id: string; kind: 'ellipse'; x: number; y: number; w: number; h: number; color: string; width: number }
  | { id: string; kind: 'arrow'; x1: number; y1: number; x2: number; y2: number; color: string; width: number }
  | { id: string; kind: 'pen'; points: Point[]; color: string; width: number }
  | { id: string; kind: 'text'; x: number; y: number; text: string; color: string; fontSize: number }
  | { id: string; kind: 'mosaic'; cells: Point[] };
```

- 坐标统一用相对画面原点的 **CSS px**。
- 撤销/重做：`shapes` + `redoStack`，上限 50（超出丢弃最早的一步）。
- 渲染：底层 `<img>` + 上层 `<canvas>`；每次变更全量重绘，绘制前按当前选区裁剪。
- 马赛克块大小固定 12 CSS px，`cells` 只存网格坐标；整图缩到 1/12 的底图由组件按「截图 + 视口尺寸」缓存，涂抹时不再每帧重算全图。
- 导出：离屏 canvas 尺寸为裁剪后的**物理像素**；底图按物理像素 1:1 绘制；标注坐标、线宽、字号乘以 `scaleX/scaleY`。
- 文字导出时按 `fontSize × scale` 重绘，避免高 DPI 模糊。
- 选区不在撤销栈内：点击选区外重新框选会直接清空已有标注（不可撤销），所以标注开始后要锁定选区。

## 8. 选区

纯函数放 `src/lib/screenshot.ts`，便于单测：

- `normalizeSelection(start, end, bounds)`：任意方向拖拽 → 正矩形，夹取到画面内。
- `resizeSelection(selection, handle, delta, bounds, minSize)`：8 个把手，最小 8×8。
- `moveSelection(selection, delta, bounds)`：移动时整体夹取。
- `toCropRect(selection, scaleX, scaleY, image)`：按 §2 的取整契约换算。
- `toolbarPosition(selection, viewport, toolbarSize)`：优先选区下方，放不下放上方，再不行放选区内底部。
- `defaultFileName(now)`：`Quick-YYYYMMDD-HHmmss.png`。

锁定与工具条：

- `locked = shapes.length > 0 || 文字编辑中`；撤销到空栈后自动解锁。
- 已锁定且当前是标注工具时，选区外的按下忽略。
- 只有选择态才允许重新框选；重新框选会清空标注（选区不在撤销栈内）。
- 拖动 / 缩放选区过程中不渲染工具条与 8 个把手，松手后才出现：否则工具条会跟着拖动抖动，并可能盖住正在调整的选区。
- 右键 `preventDefault` 掉 WebView 默认菜单；双击选区复制。
- 复制 / 保存进行中忽略 `Esc` 与右键：避免「窗口关了但剪贴板已写入」。

## 9. 状态机

```
Idle → Capturing → Selecting → Idle
```

- 迁移集中在 `services/screenshot/state.rs::advance(session, event) -> Vec<Step>`：纯函数、无 IO、可表驱动测试；`ScreenshotManager` 只执行返回的动作。
- 事件：`Trigger` / `Captured{shot_id}` / `Revealed` / `Finish{shot_id}` / `Cancel` / `Failed`。
- 动作：`StartCapture` / `AwaitFirstFrame` / `ShowWindow` / `HideWindow` / `RestoreFocus` / `ClearShot` / `InvalidateCapture` / `Ignore`。
- `Capturing`：截图活跃置位 → 若浮层可见先取恢复目标并用 `HideReason::Screenshot` 立即隐藏 → 等待 80ms → 采集 → 编码 PNG → 存内存 → 创建/复用窗口 → `set_fullscreen_on_monitor` → `emit_to("screenshot", "screenshot://armed", { shot_id })` → 等 `ui_ready(shot_id)` 或超时 → 显示并聚焦 → `Revealed` 进入 `Selecting`。
- `Selecting`：前端交互；后端不主动隐藏窗口。
- 结束：`Finish` / `Cancel` 隐藏窗口 → 清空内存 → 截图活跃复位 → 尽力恢复截图前的前台窗口。
- 重复热键：`Capturing` / `Selecting` 都忽略，不重启。
- 迟到的 `Finish`（copy/save/cancel）：`shot_id` 与当前不一致时保留现场，不会作用到下一次截图。
- 采集期间 `Cancel`：只递增代次并清空图像，采集线程完成后丢弃结果，不再显示窗口。
- `ui_ready` 在前端 `img.decode()` 完成后发送；超时仍显示窗口，避免采集成功但窗口不出现。超时上限：复用窗口 500ms，首次创建 3000ms（WebView 首次加载页面）。
- 表驱动测试覆盖：重复热键、采集期间取消、窗口未显示时 finish、过期 `shot_id`、采集失败、选择期间取消。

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

- `bgra_to_rgba` 正常/边界（长度不符）——已实现。
- base64 解码正常/非法输入——已实现；体积上限只靠常量约束，未单独测试。
- 状态机 `advance` 表驱动（重复热键、采集期间取消、窗口未显示时 finish、过期 `shot_id`、采集失败）——已实现。
- X11 像素解包：`unpack_pixels` 已抽成只吃数据的纯函数，合成 mask / stride 的单测待补（需 Linux 环境）。
- 显示器完整矩形与工作区的区分：依赖真机（Windows `rcMonitor` / RandR `MonitorInfo`），只做手测。

### 前端

- 选区归一化、夹取、最小尺寸。
- CSS ↔ 物理坐标换算（缩放 1 / 1.5 / 2，奇数坐标）。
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
| `tauri-plugin-dialog = "2"` + `@tauri-apps/plugin-dialog` | 另存为对话框；已安装（Rust 2.8.4 / JS 2.9.0） |
| 无新增 `windows` crate feature | 现有 GDI / HiDpi / WindowsAndMessaging 已覆盖 |

## 14. 后置

Wayland portal、macOS、贴图、OCR、窗口自动识别、滚动截图、Windows 跨屏选区、橡皮擦/高亮笔、工具栏拖动、自定义协议传输、asset + `crossOrigin` 方案。
