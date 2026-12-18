# T-708 mini-design

## 改动文件

- `src-tauri/src/services/calc.rs`（新增）：表达式归一化 + tokenizer + 递归下降求值 + 结果格式化，纯函数无平台依赖。
- `src-tauri/src/commands/launcher.rs`（修改）：`launcher_query` 命中时置顶计算行并抑制翻译/搜索；`launcher_execute` 新增 `calc:` 前缀。
- `src-tauri/src/models.rs` / `services/mod.rs`（修改）：`LauncherKind::Calc`、`Settings.calc_enabled`、模块注册。
- `src/lib/launcher.ts` / `clipboard.ts` / `windows/LauncherPanel.tsx` / `windows/SettingsPanel.tsx`（修改）：`calc` kind、`=` 徽章、开关。
- 文档：launcher product/design、global、convert、IPC、RELEASE-TEST、TASKS。

## 模块交互

`commands::launcher` → `services::calc`（纯计算）→ `platform::clipboard`（复制结果）；浮层关闭复用 `services::window::OverlayManager`。

## 关键决策

- 触发门槛：归一化后至少 1 个数字 + 1 个运算符/括号；纯数字不算，避免干扰应用搜索。
- `%` 双语义：后接数字/标识符/`(` 为取余，否则为百分号（`10%3` = 1，`200*10%` = 20）。
- 命中计算时抑制翻译/搜索行，只留计算 + 应用，保证 Enter 默认复制结果。
- `calc:` key 只带归一化表达式，执行时后端重新求值，不信任前端结果。
- 失败静默（不显示计算行），执行阶段求值失败才返回中文错误。

## 错误处理

- 非法/除零/非有限值/超长/嵌套过深 → `evaluate` 返回 `None`，查询阶段直接跳过。
- 执行阶段表达式失效 → `AppError::LaunchFailed("算式无法计算")`，浮层保留并提示。
- 剪贴板写入失败 → 原样上抛，浮层不关闭。

## 测试策略

- 单测：优先级、右结合乘方、一元负号、取余/百分号、函数/常量、全角归一化、浮点格式化、拒绝非算式。
- 前端：计算行徽章与置顶、Enter/Ctrl+Enter 执行参数、无计算行时原行为不变、设置开关。
- 手测：`Alt+Space` 输入算式 → Enter → 原窗口粘贴；关闭开关后不再出现计算行。

## 评审记录

**评审模型**：GLM-5.3-Flash
**评审级别**：L2
**评审日期**：2026-12-18

### 第 1 轮：FAIL

**BLOCKER（已修复）**

1. **划词预填的电话/日期会被误判为算式**
   - 问题：`400-123-4567`、`2024-05-01` 是合法四则表达式，预填后会置顶荒谬结果并抑制搜索/翻译行。
   - 修复：`launcher_query` 新增 `fromPrefill`，预填来源不触发计算；`calc.rs` 增加日期形状与电话/编号形状拒绝，并补对应单测。

**NONBLOCK（已处理）**

1. `%` 双语义边界用例：已补 `10%(3)`、`(10%)`、`10%%`、`%10`、`10%` 单测。
2. 格式化策略与前端分支：已明确 10 位小数 + 科学计数法；`groupLabel` 与图标已加 `calc` 分支。

### 第 2 轮：PASS

- 确认两条防线均已落地：`from_prefill` 闸门 + 日期/电话形状拒绝。
- 形状启发式漏网的输入仍由预填来源闸门兜住；用户主动编辑后输入意图明确，允许计算。
- 结论：BLOCKER 已解决，设计通过。
