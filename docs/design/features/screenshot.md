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

- 应用启动时由 `screenshot::warm_up` 预创建隐藏窗口，之后复用；首次截图不必再等 WebView 初始化与首帧合成（否则第一次截图会闪一下）。`ensure_window` 幂等，首次截图仍会复用/补齐。
- 定位与铺满统一用 `window.set_fullscreen_on_monitor(PhysicalPosition::new(monitor.x, monitor.y))`。
  - 不用「`set_position` + `set_fullscreen(true)`」：窗口已全屏时 `set_position` 不保证换屏，换到分辨率不同的显示器会出现覆盖溢出或露出任务栏，选区与冻结画面错位。
  - 每次截图都重新调用，窗口保持全屏状态；关闭只 `hide()`，不回退全屏。
- 采集与覆盖都用显示器的**完整矩形**（`rcMonitor`，含任务栏 / X11 面板）。
- 属性：`decorations(false)`、`always_on_top(true)`、`skip_taskbar(true)`、`shadow(false)`、`visible(false)`、`resizable(false)`、`background_color(#000)`。
- 窗口与页面根背景固定 `#000`：`ui_ready` 超时兜底显示时不会白屏。窗口底色显式设黑，因为页面 `body` 是透明的（浮层需要），WebView 首帧不能保证已画出根节点的黑底。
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
  - `overlay_hide` 命令直接返回：截图期间浮层是冻结画面的一部分，不能被 Esc 等路径关掉；
  - 浮层的失焦自动隐藏跳过（见下），`deliver_prefill` 跳过，避免迟到预填写进冻结画面；
  - 单实例回调同样忽略。
- 浮层与截图的关系（详见 §2.1）：
  - 浮层可见且稳定显示、面板与鼠标所在显示器相交 → **不隐藏**，作为冻结画面的一部分；结束后把焦点还给浮层。
  - 否则（`Hiding` / 动画超时 / 不在该显示器）→ 退回旧行为：`HideReason::Screenshot` 立即隐藏、不恢复焦点，结束后恢复 `prev`。
- 恢复目标在任何状态变化**之前**取：浮层可见用 `overlay.prev_window()`，否则 `capture_foreground()` 并排除本进程的 `overlay` / `screenshot` 窗口（Windows 按 hwnd 精确排除，设置窗口仍可作为恢复目标；Linux 拿不到 XID，按进程过滤，设置窗口不会成为恢复目标——已知限制）。
- Wayland：`begin` 在连 X11 之前先判 `platform::screenshot::is_unsupported_session()`，直接返回 `ScreenshotUnsupported`；否则纯 Wayland 会先报「X11 connect failed」的内部错误，用户看不到「切换 X11」的提示。

### 2.1 浮层参与冻结画面

不隐藏浮层，靠全屏置顶的截图窗口压在浮层上面，视觉上仍是"冻结画面里带着浮层"。

- **参与判定**（`overlay_participates`，纯函数 + 表驱动测试）：`Shown` 且面板矩形经 `clip_windows_to_monitor` 后仍 ≥ 8px。`Showing` 会截到半透明面板、`Hiding` 之后还有一次焦点恢复，都不参与。
- **等待稳定**：`wait_overlay_settled` 轮询状态，最多 300ms（`90ms` 退场动画 + `150ms` 焦点恢复 + 余量）；超时按不参与处理并立即隐藏。
- **面板矩形**：`services/window.rs::panel_screen_rect` 取浮层自己的 `outer_position` / `inner_size`（物理像素），按浮层自己的 `scale_factor` 内缩 `OVERLAY_SHADOW_PADDING = 28` 逻辑像素——**不能**用采集显示器的 scale，混合 DPI 下会算错高亮框。纯函数 `inset_rect` 单测覆盖 100%/125%/150%/200% 与过小矩形。
- **悬停候选**：平台窗口枚举会过滤本进程窗口，所以把面板矩形和 `json-detail` 的 outer rect 插到 `windows` 头部（`windows` 只用于命中测试，不影响导出裁剪）。JSON 详情无阴影留白，直接用 outer rect。位置固定在最前：其它应用的置顶窗口若压在浮层上，命中仍算浮层（已知近似）。
- **点击穿透**：`window.show()` 之前对可见的 `overlay` / `json-detail` 设 `set_ignore_cursor_events(true)`。个别 WM 可能把它们排在截图窗口之上，透明留白（696×536 窗口里的 640×480 之外）会吃掉画布点击。放在 show 前而不是采集前：首次创建截图窗口要等 WebView 加载（最长 3s），那段时间浮层仍在用户眼前。Linux X11 的点击穿透走输入区裁剪，行为未在真机验证（见手测清单）。
- **焦点**：`show` 后 `ensure_shot_focus` 轮询 300ms、最多重试 3 次 `set_focus`；失败只记日志（点击画布可自愈）。截图窗口失焦时如果焦点在浮层上，先抢回截图窗口再判断是否取消，避免"按 Alt+A 闪一下就没了"。
- **结束回焦**：`ActiveShot.overlay_visible` 标记是否参与。参与则隐藏截图窗口 → flush → 清点击穿透 → 恢复浮层/详情置顶 → 浮层 `set_focus`（`refocus_after_screenshot`：不改状态、不重发 `overlay://shown`，面板不卸载，查询词与转换链原样保留）；浮层已不在显示状态则退回 `restore(prev)`。不参与则直接 `restore(prev)`。
- **点击穿透的所有权**：`Inner.overlay_click_through` 记录是否设过，`reset` / `apply` 都会 `clear_click_through`（幂等，失败兜底也能复位）。
- **保存对话框**：`screenshot_set_modal(true)` 同时把截图窗口、浮层、详情降为非置顶，否则 topmost 浮层会压在原生对话框上；关闭时先恢复截图窗口置顶再聚焦。保存成功后前端不再调 `set_modal(false)`，结束路径里统一恢复浮层/详情置顶。
- **跨屏**：浮层在别的显示器时判定为不参与，浮层先隐藏、焦点回原窗口，不会留下一个无焦点的孤儿浮层。

### 窗口识别（悬停高亮）

未拖框时高亮光标下的顶层窗口、其余区域压暗，单击直接选中该窗口；单击桌面空白选中整个显示器。

- **采集时刻同一线程枚举**：`capture()` 之后、截图窗口显示之前，枚举顶层窗口矩形与光标位置。截图窗口盖住屏幕后画面已冻结，窗口列表与冻结图同源才能保证高亮框不偏；选区交互期间不再刷新。代价：交互中窗口移动时高亮是过期快照，按「看到的冻结画面」处理即可。
- 平台层只返回**屏幕绝对坐标**；`clip_windows_to_monitor` 在服务层裁剪成**显示器内相对坐标**（纯函数，可在任意平台单测）。
- Windows：
  - `EnumWindows`（本身按 z-order 从顶到底）遍历；过滤 `IsWindowVisible` 为假、`IsIconic` 为真、DWM cloaked、面积为 0、本进程窗口、`WS_EX_TRANSPARENT`（点击穿透）、`WS_EX_TOOLWINDOW` + `WS_EX_NOACTIVATE`（Tauri / Electron 的 16×16 消息窗口；任务栏没有 NOACTIVATE，不会被误伤）。
  - 不过滤普通 `WS_EX_TOOLWINDOW`：可见的工具窗口 / 弹出菜单也在冻结画面里，排除后高亮会落在它背后的窗口上，反而对不上画面。
  - 矩形优先 `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)`（去掉 Win10/11 的不可见缩放边框）；失败回退 `GetWindowRect`，会多出约 7px 透明边，作为降级可接受。
  - `Progman` / `WorkerW` 保留：它们在 z-order 最底部，裁剪后正好是显示器矩形，天然承担「桌面 = 整屏」的回退语义。
- X11：
  - `_NET_CLIENT_LIST_STACKING` 取窗口列表（EWMH 规范是**自下而上**，反转后为自上而下）；取不到时回退 `query_tree`（同样是自下而上）。
  - 过滤 `map_state != Viewable`、`override_redirect`、`_NET_WM_STATE_HIDDEN`、`_NET_WM_PID == 本进程`。
  - 位置：`get_geometry` + `translate_coordinates(window → root)` 得到客户端区原点，再叠加 `_NET_FRAME_EXTENTS`：
    ```
    left   = client_left - extents[0]
    top    = client_top  - extents[2]
    width  = client_width  + extents[0] + extents[1]
    height = client_height + extents[2] + extents[3]
    ```
    取不到 extents 按 0 处理；单个窗口的 `translate_coordinates` 失败只跳过该窗口，不影响整批。
  - CSD（客户端自绘标题栏）窗口 `_NET_FRAME_EXTENTS` 为 0，高亮框会比含阴影的视觉边界小一圈，列入已知限制。
- **不读窗口标题、进程名**：只保留矩形，避免隐私面扩大；日志只记条数。
- 裁剪：`clip_windows_to_monitor(windows, monitor)` 保留 z-order，丢弃裁剪后小于 8×8 的项；单测覆盖部分越界 / 完全越界 / 负坐标。
- 平台接口：
  ```rust
  pub struct ScreenRect { pub x: i32, pub y: i32, pub width: u32, pub height: u32 }
  pub struct HoverInfo { pub windows: Vec<ScreenRect>, pub cursor: Option<ScreenPoint> }

  /// 采集时刻的窗口列表（屏幕绝对坐标、最上层在前）与光标位置
  pub fn hover_info() -> HoverInfo;
  ```
- 降级：枚举失败返回空列表 / `None`，前端退化为「无悬停高亮 + 单击整屏」，拖拽截图不受影响；不新增错误码。

### 悬停与点击（前端）

- `payload` 里的矩形是显示器内物理像素，按 `scale = shot.width / img.clientWidth` 换算成 CSS px；和 `toCropRect` 用同一比例，保证高亮框、选区、导出裁剪一致。
- `toViewportRect` **不取整**：物理 → CSS → 物理（导出）必须精确往返，取整会让高亮框 / 选区 / PNG 差 1px。
- `cursor` 只用于首帧种子（best-effort）：换算后先算一次 hover；鼠标一动就以指针位置为准。光标落在显示器外按未命中处理。
- 首帧种子的坐标存成**相对整图的比例**（`cursorRef`），不存 CSS px：首次创建窗口时 WebView 可能还在 640×480 布局，等全屏 resize 到真实视口后按新尺寸重新换算，第一帧就不会先显示整屏、再被鼠标修正。
- 视口变化（全屏 resize、缩放）时重算 `hoverWindowsRef`；只要**还没选区、鼠标也还没动过**（`pointerMovedRef`），就用 `seedHover` 重新播种。视口 ≤0（隐藏/未布局）时跳过，避免 1px 假整屏。
- 视口监听同时用 `ResizeObserver`（根节点）和 window `resize`：首次创建时全屏 resize 可能早于监听器挂载，只靠 `resize` 会漏掉。
- `seedHoverRect(cursor, windows, viewport)` 是纯函数：命中窗口用窗口矩形，光标未知 / 桌面空白回退整个视口。
- `ui_ready` 在 `img.decode()` 之后等一帧（`requestAnimationFrame`，32ms 超时兜底）再发：确保新图 + 悬停高亮已经合成，复用截图窗口时不会先闪一下上一张截图；隐藏窗口的 rAF 可能被节流，超时兜底避免后端一直等到超时。
- 未选中时按下：位移 < 4 CSS px 视为点击 → 选中光标下窗口；命中不到窗口（桌面空白）→ 选中整屏。规则与当前工具无关（未选中时先选区域，才能画标注）。
- 位移 ≥ 4 px 进入自由框选；拖动期间不渲染悬停高亮。
- 已选中且 `tool === 'select'` 时，点选区外同样按「点击选窗口 / 整屏」处理；标注工具下点选区外一律忽略（保持标注坐标不错位）。
- 位移在 4–8px 之间（超过点击阈值但不足最小选区）：按起点位置的窗口 / 整屏处理，而不是清空选区——避免「点一下手抖什么都没发生」。
- 双击复制只在「按下时选区已存在」时生效（`selectionGestureRef === 'existing'`）：快速点 A 再点 B 是重选，不应静默写剪贴板。
- 高亮渲染：目标矩形 1px 白描边 + 尺寸标签，外部用 `box-shadow: 0 0 0 9999px rgba(0, 0, 0, 0.45)` 压暗，目标保持 0% 压暗（原亮度）。目标覆盖整个视口（桌面 / 最大化窗口）时不画描边、不压暗，只显示「整个显示器 · 单击选择」。
- 纯函数（`src/lib/screenshot.ts`）：`windowAt`（列表最上层在前，返回第一个命中）、`seedHoverRect`（首帧悬停种子）、`selectionFromClick`（命中窗口返回该矩形，否则整屏）、`isClickGesture`（阈值 4px）、`toViewportRect`（物理 → CSS，不取整）。
- 性能：hover 只在命中矩形变化时 setState；`0 0 0 9999px` 阴影每帧重绘代价高，靠去重避免同一窗口内反复触发。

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
- `ScreenshotPayload` 一并携带 `windows` 与 `cursor`：窗口矩形只有几十条，跟图走可以省一次 IPC 往返，也天然和 `shot_id` 对齐；失败时是空数组，前端忽略。浮层参与时，面板本体与 `json-detail` 的矩形会插在最前面（见 §2.1）。

## 5. IPC

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `screenshot_payload` | `shot_id` | `{ shot_id, png_base64, width, height, windows, cursor }` | 截图窗口按 shot_id 拉取图像与悬停窗口矩形 |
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

## 7.1 工具条

独立组件 `src/components/ScreenshotToolbar.tsx`，props 驱动、纯展示，不读主题变量。

- **固定深色玻璃**：`rgba(20, 22, 27, 0.9)` + `backdrop-filter: blur(12px)` + `1px rgba(255,255,255,0.12)` 描边 + 投影，圆角 10px。样式集中写在 `index.css` 的 `.qw-shot-*`，不依赖 `--surface / --text / --border`：主题是浅色时这些 token 在深色工具条上不可读。工具条根节点显式声明 `color`，子元素不再继承主题文字色。
- **两行布局**：第一行「工具 + 撤销/重做 + 贴图/保存/复制/取消」，第二行「颜色 + 线宽 + 快捷键提示」。全部选项常驻可见，不引入弹出层。
- **图标用内联 SVG**（1.6 描边），不用 `▭ ◯ ↗ ✎ ▦` 等字形：字形在 Windows 下尺寸与基线不齐，视觉上像缺字体。
- 当前工具用白色半透明胶囊 + 内描边；「复制」是唯一实心主按钮；保存/贴图是 ghost；取消收成 ✕ 图标。
- 颜色块 18px，每个块自带内圈高光 + 外圈暗边（黑/白块都能分辨），选中再叠白色双环 + 深色 offset；线宽用真实粗细的横条，选中同样白环。
- **窄视口**：根节点 `max-width: calc(100vw - 16px)`，第一行允许 `flex-wrap`；高缩放 / 小屏下工具条换行而不是溢出屏幕。
- **尺寸实测**：组件用 `ResizeObserver` 上报实际宽高，`toolbarPosition` 用实测值；测量完成前回退到 `DEFAULT_TOOLBAR_SIZE`。jsdom 没有 `ResizeObserver`，组件先判存在性再监听；父组件只在尺寸变化时 setState，避免 observer 循环通知。
- 为什么不用 `bg-[var(--surface)]/95`：Tailwind 3 无法从 `var()` 拆出 alpha，这类 class 不会生成，工具条会整块透明——这是「截图时颜色看不清」的根因。新样式一律用可直接解析的 `rgba()` / 十六进制。

## 8. 选区

纯函数放 `src/lib/screenshot.ts`，便于单测：

- `normalizeSelection(start, end, bounds)`：任意方向拖拽 → 正矩形，夹取到画面内。
- `resizeSelection(selection, handle, delta, bounds, minSize)`：8 个把手，最小 8×8。
- `moveSelection(selection, delta, bounds)`：移动时整体夹取。
- `toCropRect(selection, scaleX, scaleY, image)`：按 §2 的取整契约换算。
- `windowAt(point, windows)` / `selectionFromClick(point, windows, bounds)` / `isClickGesture(start, end)` / `toViewportRect(rect, scaleX, scaleY)`：悬停与单击（§2）。
- `toolbarPosition(selection, viewport, toolbarSize)`：优先选区下方，放不下放上方，再不行放选区内底部。
- `defaultFileName(now)`：`Quick-YYYYMMDD-HHmmss.png`。

锁定与工具条：

- `locked = shapes.length > 0 || 文字编辑中`；撤销到空栈后自动解锁。
- 已锁定且当前是标注工具时，选区外的按下忽略。
- 选区由拖拽创建时，在同一手势里清空旧标注（选区不在撤销栈内）；标注工具下点击选区外不会重新框选（避免标注坐标与选区错位），要换选区先切回选择工具或清空标注。
- 未选中时单击与工具无关：先选窗口 / 整屏，再画标注。
- 拖动 / 缩放选区过程中不渲染工具条与 8 个把手，松手后才出现：否则工具条会跟着拖动抖动，并可能盖住正在调整的选区。
- 右键 `preventDefault` 掉 WebView 默认菜单；双击复制只在「按下时选区已存在」时生效（§2），避免快速重选时静默写剪贴板。
- 复制 / 保存进行中忽略 `Esc` 与右键：避免「窗口关了但剪贴板已写入」。
- 未选中时的点击判定见 §2「悬停与点击」：位移 < 4px 选窗口（桌面则整屏），≥ 4px 才进入自由框选。

## 9. 状态机

```
Idle → Capturing → Selecting → Idle
```

- 迁移集中在 `services/screenshot/state.rs::advance(session, event) -> Vec<Step>`：纯函数、无 IO、可表驱动测试；`ScreenshotManager` 只执行返回的动作。
- 事件：`Trigger` / `Captured{shot_id}` / `Revealed` / `Finish{shot_id}` / `Cancel` / `Failed`。
- 动作：`StartCapture` / `AwaitFirstFrame` / `ShowWindow` / `HideWindow` / `RestoreFocus` / `ClearShot` / `InvalidateCapture` / `Ignore`。
- `Capturing`：截图活跃置位 → 取恢复目标 → 若浮层可见：等待动画稳定并判定是否参与（参与则不隐藏，否则 `HideReason::Screenshot` 立即隐藏）→ `PinManager::hide_all` → 等待 80ms → 采集 → 编码 PNG → 存内存 → 创建/复用窗口 → `set_fullscreen_on_monitor` → 显示前设点击穿透 → `emit_to("screenshot", "screenshot://armed", { shot_id })` → 等 `ui_ready(shot_id)` 或超时 → 显示并聚焦（`ensure_shot_focus`）→ `Revealed` 进入 `Selecting`。
- `Selecting`：前端交互；后端不主动隐藏窗口。
- 结束：`Finish` / `Cancel` 隐藏窗口 → 清空内存 → 截图活跃复位 → 清点击穿透 → 参与过则恢复置顶并回焦浮层，否则尽力恢复截图前的前台窗口。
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
- 窗口矩形裁剪 `clip_windows_to_monitor`：部分越界、完全越界、负坐标、保持 z-order——已实现。
- 浮层参与判定 `overlay_participates`：`Shown` 参与、`Showing`/`Hiding`/`Hidden` 不参与、跨屏不参与、露出不足 8px 不参与、无矩形不参与——已实现。
- 面板矩形 `inset_rect`：100%/125%/150%/200% 的阴影留白换算与过小矩形——已实现。
- `ScreenshotPayload` IPC 契约：字段集合与前端 fixture 一致——已实现。
- X11 像素解包：`unpack_pixels` 已抽成只吃数据的纯函数，合成 mask / stride 的单测待补（需 Linux 环境）。
- 平台窗口枚举（`EnumWindows` / `_NET_CLIENT_LIST_STACKING`、DWM 边界、frame extents）：依赖真机，只做手测。

### 前端

- 选区归一化、夹取、最小尺寸。
- CSS ↔ 物理坐标换算（缩放 1 / 1.5 / 2，奇数坐标）。
- 窗口命中 `windowAt`：重叠时取最上层、边界点算命中、列表顺序不被改写。
- 点击判定 `isClickGesture`（阈值内/外）与 `selectionFromClick`（命中窗口 / 桌面回退整屏 / 部分越界窗口不回退）。
- 窗口矩形物理 → CSS 换算 `toViewportRect`：往返不丢像素（`toCropRect(toViewportRect(r)) === r`，缩放 1 / 1.5 / 2）。
- 工具栏位置夹取。
- 撤销/重做栈。
- 文件名格式。
- 工具条组件：点击回调、当前工具/颜色/线宽选中态、`busy` 时动作按钮禁用、jsdom 无 `ResizeObserver` 时不崩。
- IPC 契约：`ScreenshotPayload` 字段集合。
- 键盘：Esc、Enter、Ctrl+C、Ctrl+S、Ctrl+Z、工具切换；输入法组合期间不响应。

### 手测

- Windows 11：100% / 150% / 200%，单屏与双屏。
- **A 屏（2560×1440@150%）截图 → Esc → 光标移到 B 屏（1920×1080@100%）再截图**，覆盖完整、无任务栏残留。
- 混合 DPI 交替截图，核对选区边缘与导出 PNG 像素一致。
- 悬停高亮：记事本、Chrome、VS Code、任务栏、桌面空白；单击后选区与高亮框像素一致。
- 工具条在浅色截图（白底网页）与深色截图（深色 IDE）上文字/颜色块都清晰可辨。
- 浮层打开时按截图热键：浮层出现在冻结画面里，悬停/单击能选中面板；`Esc` 后回到浮层，输入与转换链保留。
- 浮层打开时截图复制/保存：结束后焦点在浮层，不回到截图前的应用。
- 浮层在 A 屏、光标在 B 屏按截图热键：B 屏画面不含浮层，结束后焦点回原应用。
- 保存对话框打开时浮层不压住对话框；保存成功后浮层仍置顶。
- 剪贴板浮层 + JSON 详情同时打开时截图：两者都在画面里，悬停能分别选中。
- 选区中 Alt+Tab、按 `Alt+Q`、点托盘，确认不会叠加浮层或卡死。
- 记事本、Chrome、VS Code 截图复制/保存；管理员窗口。
- Linux X11：GNOME / KDE，单屏与双屏；悬停高亮含窗口管理器标题栏；面板 / 隐藏窗口不出现在高亮里。
- Wayland：确认给出明确提示，不崩溃。

## 13. 依赖

| 依赖 | 理由 |
|---|---|
| `x11rb = { version = "0.13", features = ["image", "randr"] }` | X11 `GetImage`、RandR 显示器枚举；已在 Cargo.lock 中 |
| `base64 = "0.23"` | 复用锁文件里已有的 0.23.1，不新增版本 |
| `tauri-plugin-dialog = "2"` + `@tauri-apps/plugin-dialog` | 另存为对话框；已安装（Rust 2.8.4 / JS 2.9.0） |
| 无新增 crate；`windows` 增加 `Win32_Graphics_Dwm` feature | `DwmGetWindowAttribute` 取窗口视觉边界 / cloaked 状态 |

## 14. 后置

Wayland portal、macOS、贴图、OCR、滚动截图、Windows 跨屏选区、滚轮切换父子窗口、橡皮擦/高亮笔、工具栏拖动、自定义协议传输、asset + `crossOrigin` 方案。
