# 贴图 — 设计

对应产品文档：`docs/product/features/pin.md`

## 1. 模块划分

```
commands/pin.rs                 参数校验、IPC
services/pin.rs                 PinManager：窗口、图像生命周期、隐藏/恢复
platform/focus.rs               show_without_activating()：显示但不抢前台
src/windows/PinWindow.tsx       拉图、Esc、拖动
```

依赖方向：`commands → services → platform`。

## 2. 窗口

- 每张贴图一个窗口，label `pin-<id>`；`capabilities/default.json` 的 `windows` 用 `pin-*` 匹配，并补 `core:window:allow-start-dragging`（拖动窗口用）。
- 属性：`decorations(false)`、`always_on_top(true)`、`skip_taskbar(true)`、`shadow(false)`、`resizable(false)`、`focused(false)`、`visible(false)`。
- 位置/尺寸用**物理像素**：`set_position(PhysicalPosition)`、`set_size(PhysicalSize)`。
  - 坐标与裁剪框一致：`absolute = monitor.x + crop.x`，尺寸 = `crop.width × crop.height`。
  - 不用逻辑像素：跨屏缩放不一致时不会错位。
- 显示走 `platform::focus::show_without_activating()`：Windows 用 `SW_SHOWNOACTIVATE`，避免贴图一出现就抢走用户正在使用的前台；Linux 用 `window.show()`，由 WM 决定。
- 建窗必须在 async 命令里通过 `spawn_blocking` 执行：Tauri 的同步命令运行在主线程，而 `WebviewWindowBuilder::build()` 会等待主线程完成，直接调用会死锁、整机界面冻结。

## 3. 图像传输

- `pin_create` 接收前端导出的 PNG base64 与裁剪框，后端持有到 `pin_ready`。
- 贴图窗口挂载后 `pin_payload` 拉图，`img.decode()` 完成后 `pin_ready`；后端释放 base64 并显示窗口。
- 兜底：1500ms 内没收到 `pin_ready` 也显示窗口，避免贴图永远不出现。
- 体积上限与截图一致（44MB base64）；不落临时文件。

## 4. 生命周期

```
create → 隐藏、持有 base64 → pin_ready / 超时 → shown
Esc → pin_close → 销毁窗口 + 删状态
Destroyed → 删状态（兜底）
```

- 关闭由前端 `Esc` 调 `pin_close`；`on_window_event` 里再监听 `Destroyed` 兜底，避免状态泄漏。
- 应用退出即全部消失，不持久化。

## 5. 与截图集成

- `ScreenshotManager::prepare` 在确定浮层是否参与冻结画面之后、启动采集线程之前调用 `PinManager::hide_all`。贴图永远不参与冻结画面。
- 截图结束（`apply`）与失败兜底（`reset`）调用 `show_all`。
- `hide_all` 只在存在已显示贴图时置位 `hidden_by_screenshot`；`show_all` 只在置位时恢复，避免每次截图都无谓地 raise 贴图、抢焦点。
- 恢复顺序：隐藏截图窗口 → 恢复贴图 → 恢复焦点，保证最终前台仍是用户原来的窗口。
- `pin_create` 校验 `shot_id` 仍有效，并用该截图记录的显示器矩形把裁剪框换算成绝对坐标。

## 6. 测试

### Rust

- `pin-<id>` label 往返解析；非贴图 label 拒绝。

### 前端

- 按 label 拉图并上报 `pin_ready`；`Esc` 调 `pin_close`；左键按下调用 `startDragging`。

### 手测

- 多张贴图并存；`Esc` 只关聚焦那张；拖动、跨屏位置正确。
- 有贴图时截图：贴图隐藏、不进入冻结画面，结束后恢复。
- 取消 / 采集失败后贴图恢复。
- 设置页、全屏应用、Alt+Tab 下贴图表现。