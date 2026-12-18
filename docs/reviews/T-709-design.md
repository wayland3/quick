# T-709 设计：截图保留主浮层

## 目标

启动器 / 转换 / 剪贴板浮层打开时按截图热键，浮层不再被预先隐藏，而是作为冻结画面的一部分被截进去；截图结束（复制 / 保存 / 取消）后回到原浮层，输入与转换链保留。

## 改动文件

- `src-tauri/src/services/screenshot/mod.rs`（修改）：`prepare` 不再无条件隐藏浮层；参与判定与悬停矩形；显示前后焦点校验；结束回焦；点击穿透所有权；失败兜底复位。
- `src-tauri/src/services/window.rs`（修改）：`panel_screen_rect` / `inset_rect`（面板本体矩形）、`refocus_after_screenshot`、`deliver_prefill` 截图期守卫；`HideReason::Screenshot` 仅用于"不参与"降级。
- `src-tauri/src/lib.rs`（修改）：浮层/详情的失焦自动隐藏在截图期间跳过（含 spawn 前与线程内两处）。
- `src-tauri/src/commands/mod.rs`（修改）：`overlay_hide` 截图期间忽略。
- `src-tauri/src/commands/screenshot.rs`（修改）：保存对话框期间截图窗口 + 浮层 + 详情一起降级置顶。
- 文档：`docs/product/features/{global,screenshot}.md`、`docs/design/features/{screenshot,global,pin}.md`、`docs/design/ARCHITECTURE.md`、`docs/design/RELEASE-TEST.md`、`TASKS.md`。

## 关键决策

- **不隐藏浮层**：`App.tsx` 收到 `overlay://hidden` 会在 90ms 后卸载面板并清空输入。从未 hide 就没有这个事件，面板组件一直挂着，状态天然保留；比"隐藏后 resume"少一套挂起/恢复事件。
- **谁压谁**：截图窗口是全屏置顶并抢焦点，浮层留在它下面。为避免个别 WM 把浮层排在截图窗口之上，显示前对浮层与详情设点击穿透（透明留白 696×536 里的 640×480 之外不会吃掉画布点击）。
- **参与判定**：`Shown` 且面板与采集显示器相交（`overlay_participates`）。`Hiding` 之后还有一次焦点恢复，`Showing` 会截到半透明面板；跨屏时浮层不在画面里，回焦会把焦点丢到另一块屏。都不参与，退回旧行为（`HideReason::Screenshot` 立即隐藏）。
- **高亮矩形**：平台窗口枚举过滤本进程窗口，所以把面板本体矩形（按浮层自己的 scale 内缩 28 逻辑像素）与 `json-detail` 的 outer rect 插到 `windows` 头部。`windows` 只用于命中测试，不影响导出裁剪。
- **焦点**：`show` 后轮询确认截图窗口拿到前台；浮层抢回焦点时先抢回而不是自取消（`ScreenshotManager::on_blur` 的 150ms 自取消原本会表现为"按 Alt+A 闪一下就没了"）。
- **结束路径**：隐藏截图窗口 → flush → 清穿透 → 恢复置顶 → 浮层 `set_focus`，不改状态、不重发 `overlay://shown`；不参与时才恢复 `prev`。
- **保存对话框**：原生存档对话框不是置顶窗口，topmost 浮层会压住它；打开对话框时三方一起降级，关闭时先恢复截图窗口置顶再聚焦。

## 错误处理 / 兜底

- 点击穿透与置顶都有所有权标记：`Inner.overlay_click_through` 记录是否设过，`reset` / `apply` 幂等复位，窗口创建失败路径也覆盖。
- 截图期间浮层失焦不自动隐藏；`overlay_hide` 命令忽略；`deliver_prefill` 丢弃，避免迟到预填写进冻结画面。
- 回焦失败只记日志：点击画布会激活截图窗口，不会卡死。

## 测试策略

- 纯函数：`overlay_participates`（`Shown` / `Showing` / `Hiding` / `Hidden`、跨屏、露出不足 8px、无矩形）、`inset_rect`（100%/125%/150%/200%、过小矩形）、`clip_windows_to_monitor`（已有）。
- 手测：浮层三种模式截图、复制/保存/`Esc` 回焦、跨屏、150%/200%、保存对话框、JSON 详情同开。

## 评审记录

**评审模型**：只读评审代理（general）
**评审日期**：2026-12-18
**结论**：PASS WITH CHANGES（3 BLOCKER / 6 MAJOR / 15 MINOR）

Blocker 与处理：

1. 跨屏参与规则 → 改为"可见 + `Shown` + 与采集显示器相交"，不相交退回旧行为并隐藏，避免孤儿浮层。
2. 截图窗口抢不到前台 / 浮层抢回焦点 → 加 `ensure_shot_focus` 轮询重试、失焦时先抢回焦点再考虑取消、显示前后各一层日志。
3. 点击穿透所有权 → `Inner.overlay_click_through` + `clear_click_through` 幂等复位，`reset` 覆盖创建失败路径。

Major 与处理：保存对话框置顶（三方同时降级）、`Hiding` 等待预算放宽到 300ms 并超时降级、失焦抑制放在 spawn 之前、`overlay_hide` 守卫、JSON 详情纳入画面与悬停。

未采纳：新增平台级"强制置顶/激活"API（`AttachThreadInput` 兜底）。当前 `set_focus` 重试 + 失焦回收已能自愈，新增平台 API 的收益不足以覆盖跨平台风险，留作后续问题。
