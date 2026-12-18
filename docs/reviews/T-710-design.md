# T-710 实现评审记录

**评审方式**：只读评审代理（general），2026-12-18
**结论**：PASS WITH CHANGES（1 BLOCKER / 3 MAJOR / 若干 MINOR）

## BLOCKER（已修复）

- **路径/URL 被当成句子**：`C:\Program Files`、`https://example.com/a b` 会命中「像句子」，默认 Enter 从搜索变成打开 Google 翻译。
  - 修复：`services/translate.rs` 增加 `is_path_or_url`（`://` / `\` / 前导 `/` / `~/`），`looks_like_sentence` 先排除；补表驱动测试。
  - 评审基于修复前的快照，该项已在评审返回前落地。

## MAJOR（待处理）

1. **多词应用名误伤**：`visual studio code`、`git status` 会追加「Google 翻译」行，且排在搜索前，默认 Enter 变成打开翻译。
   - 候选：应用结果整串精确/前缀命中时抑制该行；或 ASCII 提高门槛（≥3 词/句末标点）；或保留现状并在文档写清取舍。
2. **配额按开关盲扣**：`translate_cost` 在本地词典未命中时也扣 1 条；句子场景本地+在线各扣 1 条但只出现 1 行。默认应用条数 5 无感，设到 7–10 时会少显示一个应用。
   - **已处理（2026-12-18）**：按产品选择「给整句翻译增加一个额度」——本地翻译按实际命中计位，整句翻译行不占 10 条预算、作为额外第 11 行；搜索条数按 `min(3)` 收敛；应用至少保留 3 条。`compute_apps_cap` 纯函数 + 表驱动测试。
3. **URL 长度**：300 个中文经 `urlencoding` 后约 2.7k 字符，可能超过浏览器/Shell 上限。建议编码后再判一次长度（≤1900）或按 UTF-8 字节限制。

## MINOR

- 打开浏览器失败被包成 `Internal`，用户只看到「发生内部错误」；建议改 `LaunchFailed`（与 `execute_search` 一起统一）。
- `execute_translate` 用 `trim_start_matches` 会重复剥离前缀；建议改 `strip_prefix` 一次。
- 纯标点（`？！`）会出翻译行；建议要求至少一个字母/CJK。
- footer「Ctrl+Enter 不关闭」对浏览器行不成立（打开浏览器必然失焦隐藏）；建议改文案或文档注明。
- 图标字体栈缺 `'Noto Sans CJK SC'`，Linux 无雅黑时「文」可能 tofu。
- `hasMixedTypes` 语义实为「有工具行」，`groupLabel` 的 translate/search/calc 分支在这些 kind 出现时走不到；建议改名/合并。
- 日志打印完整 URL（含用户原文）；建议只记 host/长度。
- 测试补充：`visual studio code`、纯标点、300/301 边界、编码后长度、旧 JSON `translate_web_enabled` 默认值。

## 已确认正确

- `translate-web:` 在 `translate:` 之前分发，`strip_prefix` 解析稳定；查询带 `:`/换行/首尾空白时不丢内容。
- 显示判定与 URL 构建的 300 字符边界一致；方向都走 `detect_language`。
- 设置与契约（`Settings.keys.json`、契约 fixture、设置页测试）全部对齐，旧 JSON 走 `default_true`。
- 24px 图标几何不重叠、不溢出；品牌图标与本地「译」徽章区分成立。
