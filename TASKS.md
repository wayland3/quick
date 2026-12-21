# 任务清单

## 当前焦点

### T-701 截图（区域选择 + 标注 + 保存）

**状态**：✅ 已完成

**目标**：热键 → 冻结画面 → 拖拽选区 → 标注 → 复制 / 另存为，交互参考 Snipaste。

**规格**：`docs/product/features/screenshot.md`
**设计**：`docs/design/features/screenshot.md`

**范围（v1）**

- Windows 10/11 + Linux X11
- 区域选择：拖拽、移动、8 向缩放；标注开始后锁定选区
- 标注：矩形、椭圆、箭头、画笔、文字、马赛克；撤销 / 重做；颜色 / 线宽
- 复制到剪贴板（自动进入剪贴板历史）、另存为 PNG
- 热键可改绑，默认 `Alt+A`

**不做（后置）**

- Wayland（需要 xdg-desktop-portal）
- macOS
- OCR、窗口自动识别、滚动截图
- Windows 跨显示器选区（v1 只截鼠标所在显示器）

**切片**

1. [x] **T-701a 采集 + 选区 + 复制**
   - `platform/screenshot.rs`（Windows GDI / Linux X11）
   - `screenshot` 独立窗口 + 选区交互 + 复制
2. [x] **T-701b 标注**
   - 矩形 / 椭圆 / 箭头 / 画笔 / 文字 / 马赛克
   - 撤销 / 重做（上限 50）、颜色、线宽
3. [x] **T-701c 保存 + 设置**
   - 另存为（`tauri-plugin-dialog`）、工具栏保存按钮、`Ctrl+S`
   - 保存对话框期间暂停失焦取消
   - 设置页「截图热键」行

### T-702 贴图（截图后置顶留在桌面）

**状态**：✅ 已完成

**目标**：截图选区后把画面贴在桌面原位置置顶显示，用于对照查看；不复制、不保存，聚焦后 `Esc` 关闭。

**规格**：`docs/product/features/pin.md`
**设计**：`docs/design/features/pin.md`

**范围（v1）**

- 入口：截图工具条「贴图」按钮（无快捷键）
- 点击聚焦、拖动移动、`Esc` 关闭当前贴图
- 多张并存，不限数量
- 新截图开始时隐藏全部贴图，结束 / 失败后恢复
- 不持久化，退出即清空

**不做（后置）**

- 滚轮缩放、透明度、右键菜单、贴图组、锁定
- 重启恢复贴图

### T-703 转换热键「总是打开」+ 链式转换

**状态**：✅ 已完成

**目标**：`Alt+Q` 永远打开转换；已打开时以当前高亮结果作为下一次输入重新打开。

**规格**：`docs/product/features/convert.md`
**设计**：`docs/design/features/convert.md`

**范围**

- 转换热键不再 toggle：已显示时走内容级重启（重新挂载面板 + 预填）
- 有高亮结果 → 完整值作为新输入；没有结果 → 保留最近输入
- 启动器 / 剪贴板打开时 → 先结束旧面板再打开转换
- `Hiding` 时等关闭动画结束后再打开
- 启动器 / 剪贴板热键仍保持原来的开关语义

**验收**

- 连续 `Alt+Q` 可链式转换（如时间戳 → 时间字符串 → MD5）
- 空结果时保留输入
- 关闭动画中按 `Alt+Q` 仍能打开
- `npm run verify` 全绿

### T-704 转换浮层首帧不再闪「暂无结果」

**状态**：✅ 已完成

**问题**：热键唤起转换浮层时查询尚未返回，`loading` 初值为 `false` 导致先渲染一帧「暂无结果」空态。

**改动**

- `ConvertPanel` 的 `loading` 初值改为 `true`，首帧属于「转换中…」
- 空态渲染条件收紧为 `items.length === 0 && !loading && !error`，查询失败只留页脚错误
- 新增回归测试：查询未返回前不出现「暂无结果」
- 同步 `docs/product/features/convert.md` §3 与 `docs/design/features/convert.md` §6.2

### T-705 终端命令宏

**状态**：✅ 已完成

**目标**：在设置页配置「名称 + POSIX sh 模板」，在终端里直接输入名称执行，例如 `g c`、`g p`、`g m dev`；Quick 不展示输出、不弹新窗口。

**规格**：`docs/product/features/commands.md`
**设计**：`docs/design/features/commands.md`

**切片**

1. [x] **T-705a 配置模型与设置页**
   - `Settings.custom_commands`、名称/模板校验
   - 设置页「命令」页：增删改、名称规范化、示例说明
2. [x] **T-705b 入口与 PATH**
   - 按首 token 生成同名入口（Windows 硬链接 / `.cmd`，Linux 符号链接）
   - Windows 用户 PATH + 环境广播；Linux shell rc 幂等 PATH 块
   - 设置保存与启动时对账
3. [x] **T-705c quick-cli**
   - 最长名称前缀匹配、`$1`/`$@` 参数透传
   - POSIX sh 执行、继承 stdio/cwd、退出码透传
   - Tauri 附加 bin 打包与准备脚本
4. [x] **T-705d 文档与验证**
   - 产品/设计文档、README/ARCHITECTURE/IPC/设置文档
   - Rust 单测、前端测试、CLI 手测

**验收**

- `g p`、`g c`、`g c 'aaa'` / `g c aaa`、`g m dev`、带空格参数
- 修改/重命名/删除后入口同步
- 启动器 `>` 不展示自定义命令
- `npm run verify` 全绿
- Windows PowerShell / cmd / Git Bash 至少一种手测通过

交叉评审：GLM-5.3（2026-12-17）PASS（L2，1 轮）。评审 NONBLOCK 已修复；Linux bash/zsh 手测列入发布测试。

**实现备注（2026-12-17）**：命令页交互改为行内编辑 + 列表末尾「新增命令」，去掉常驻底部表单；校验与列表更新抽到 `src/lib/commands.ts` 并补纯函数测试。前端校验补齐 Windows 设备名与模板 UTF-8 字节上限；保存等待后端结果，失败保留草稿。

交叉评审：general（2026-12-17）PASS（L1，2 轮，第 1 轮 FAIL 修复 3 条 BLOCKER），详见 `docs/reviews/T-705-commands-inline-edit.md`。

### T-706 桌面快捷方式纳入应用索引

**状态**：✅ 已完成

**问题**：下载后未安装的程序只在桌面留快捷方式，不进开始菜单 / App Paths / AppsFolder，启动器搜不到，重建索引也无效。

**改动**

- 新增 `desktop` 索引来源：当前用户桌面 + 公共桌面（Known Folder API，兼容 OneDrive 重定向；Linux 用 XDG 桌面目录）
- 合并优先级：开始菜单 > 桌面 > App Paths > UWP；同目标时其余名字保留为别名
- 修复替换显示名时旧显示名被丢弃的问题
- 桌面来源权重 0.95；扫描统计日志新增 `desktop_links` / `desktop_failed`
- 同步 `docs/product/features/launcher.md` 与 `docs/design/features/launcher.md`

**验收**

- `npm run verify` 全绿

### T-707 截图：窗口悬停高亮 / 单击选窗口 / 工具条重设计

**状态**：🚧 实现完成，待真机手测

**问题**

- 未拖框时整屏压暗 30%，画面发灰；单击落空，无法快速截单个窗口。
- 工具条用 `bg-[var(--surface)]/95`：Tailwind 3 无法给 `var()` 叠加透明度，class 不生成 → 工具条整块透明；文字/边框复用主题 token，压在任意截图上都读不清；尺寸硬编码 620×84。

**范围**

- 未选中时悬停高亮光标下顶层窗口（其余压暗 45%），单击选中；桌面空白选中整屏。
- 窗口矩形在采集同一时刻枚举（Windows `EnumWindows` + DWM 视觉边界；X11 `_NET_CLIENT_LIST_STACKING` + `_NET_FRAME_EXTENTS`），裁剪到显示器后随 `screenshot_payload` 下发。
- 单击 / 拖拽阈值 4px；4–8px 抖动回退到起点窗口；双击复制只在「按下时选区已存在」时生效。
- 工具条重设计：深色玻璃两行布局、内联 SVG 图标、`ResizeObserver` 实测尺寸、颜色/线宽选中态在深浅截图上都可读。

**切片**

1. [x] **T-707a 后端窗口枚举 + payload**
   - `platform/screenshot.rs`（Windows + X11）、`clip_windows_to_monitor` 纯函数与单测、`ScreenshotPayload` 契约
2. [x] **T-707b 前端悬停 + 单击选窗口**
   - `windowAt` / `selectionFromClick` / `isClickGesture` / `toViewportRect` 纯函数与单测
   - 悬停聚光、首帧光标种子、手势门控
3. [x] **T-707c 工具条重构**
   - `components/ScreenshotToolbar.tsx` + `.qw-shot-*` 样式 + 组件测试
4. [x] **T-707d 文档与 verify**
   - product / design / IPC / RELEASE-TEST 同步；`npm run verify` 全绿（172 前端 + 331 Rust）
5. [ ] **T-707e 真机手测**
   - Windows 100% / 150% / 200%，单击窗口 / 桌面整屏 / 拖拽框选
   - 工具条在白色与深色截图上可读；快速点两个窗口不触发复制
   - Linux X11：窗口高亮含标题栏，任务栏 / 隐藏窗口行为正确

**验收**

- 悬停高亮、单击选中、桌面整屏、拖拽框选互不冲突
- 150% 缩放下高亮框 / 选区 / 导出 PNG 像素一致
- 快速点两个窗口不会静默复制
- 工具条在白色与深色截图上都清晰；窄屏不溢出
- Windows `npm run verify` 全绿；Linux X11 窗口枚举真机手测通过

交叉评审：设计由本会话模型产出（2026-12-17），只读评审代理结论 PASS WITH CHANGES；已修正单击/工具规则矛盾、双击意外复制、4–8px 死区、前端重复 8px 单位阈值、`toViewportRect` 取整导致的 1px 偏差，并补 `ScreenshotPayload` IPC 契约测试。

### T-708 启动器计算器

**状态**：✅ 已完成（2026-12-18）

**目标**：启动器输入算式时直接显示计算结果，Enter 复制结果并关闭。

**规格**：`docs/product/features/launcher.md` §计算器
**设计**：`docs/design/features/launcher.md` §1.1

**范围**

- 算式命中置顶，抑制翻译/搜索行；单数字不触发
- 四则、括号、乘方、取余/百分号、常用函数与常量，支持全角与 `×÷`
- Enter 复制并关闭（焦点回原窗口），Ctrl+Enter 复制不关闭
- 划词预填、电话/日期形状不触发计算
- 设置「计算器」开关（默认开启）

**切片**

1. [x] **T-708a 求值器**
   - `services/calc.rs`：归一化、tokenizer、递归下降、结果格式化与单测
2. [x] **T-708b 查询/执行接线**
   - 计算行置顶、配额与翻译/搜索抑制；`calc:` key 后端重求值
   - `launcher_query` 新增 `fromPrefill`，预填不触发计算
3. [x] **T-708c 前端与设置**
   - `calc` kind、`=` 徽章、混排不显示分组标签
   - 设置页「计算器」开关、Settings 契约与前端测试
4. [x] **T-708d 文档与 verify**
   - launcher product/design、global、convert、IPC、RELEASE-TEST 同步
   - `npm run verify` 全绿（204 前端 + 341 Rust）

**验收**

- `12+3*4`、`（1＋2）×3`、`200*10%`、`sqrt(9)+pi` 结果正确
- 单数字 / 应用名 / 非法表达式 / 电话日期不产生计算行
- Enter 复制并关闭，Ctrl+Enter 不关闭
- 关闭「计算器」开关后不再出现计算行

**实现备注**

- 计算行 key 为 `calc:<归一化表达式>`，执行时后端重新求值，不信任前端结果。
- `launcher_query` 新增 `fromPrefill`，划词预填不触发计算；日期/电话形状另有形状拒绝。
- 翻译行与计算行共用 `hide_overlay_after_copy`，统一走 `OverlayManager::hide(UserCommand)`，复制后焦点回到原窗口。
- 补充（2026-12-18）：`[]`、`{}` 及全角形式按圆括号处理，支持教材式嵌套分组。

交叉评审：设计 GLM-5.3-Flash（2026-12-18）第 1 轮 FAIL → 修复预填/日期误判后 PASS，详见 `docs/reviews/T-708-design.md`；实现 GLM-5.3-Flash（2026-12-18）第 1 轮 FAIL → 修复单数字命中后 PASS（L2，2 轮），详见 `docs/reviews/T-708.md`。

### T-709 截图保留主浮层（可被截进画面）

**状态**：🚧 实现完成，待真机手测

**问题**：启动器 / 转换 / 剪贴板打开时按 `Alt+A`，代码先隐藏浮层再采集，用户无法把浮层本身截进画面。

**规格**：`docs/product/features/screenshot.md` §入口 / §流程 / §限制、`docs/product/features/global.md` §热键
**设计**：`docs/design/features/screenshot.md` §2.1

**范围**

- 浮层稳定显示（`Shown`）且面板与鼠标所在显示器相交 → 不隐藏，留在冻结画面里；截图结束后回到原浮层（输入、转换链保留），焦点在浮层。
- 浮层面板矩形作为最上层悬停/单击候选（内缩 28 逻辑像素阴影留白）；`json-detail` 一并参与。
- 筛选条件不满足（`Hiding` / 动画超时 / 跨屏）→ 退回旧行为立即隐藏并发起焦点恢复。
- 截图期间：浮层失焦不自动隐藏、`overlay_hide` 命令忽略、迟到预填丢弃；保存对话框期间三方（截图窗口 + 浮层 + 详情）一起降级置顶。
- 点击穿透与置顶复位都有所有权标记，`reset` 兜底。

**切片**

1. [x] **T-709a 参与判定与悬停矩形**
   - `overlay_participates` / `inset_rect` 纯函数与表驱动测试
   - `panel_screen_rect`、`json-detail` outer rect 插入 `payload.windows`
2. [x] **T-709b 生命周期与焦点**
   - 不再隐藏浮层；`ensure_shot_focus`、失焦回收焦点、`refocus_after_screenshot`
   - 失焦隐藏 / `overlay_hide` / `deliver_prefill` 的截图期守卫
   - 点击穿透所有权与保存对话框置顶降级
3. [x] **T-709c 文档与 verify**
   - product / design / ARCHITECTURE / pin / RELEASE-TEST 同步；`npm run verify` 全绿（344 Rust）
4. [ ] **T-709d 真机手测**
   - 启动器 / 转换 / 剪贴板打开时截图，浮层在画面里且可选中
   - 复制/保存/`Esc` 后回到浮层，输入与 `Alt+Q` 转换链保留
   - 跨屏、150%/200%、保存对话框、JSON 详情同开

**验收**

- 浮层打开时按 `Alt+A`，冻结画面与导出 PNG 都包含浮层；结束后焦点在浮层
- 浮层在别的显示器时行为与旧版一致，不留孤儿浮层
- 截图期间不会出现浮层被 Esc / 失焦关掉导致输入丢失
- `npm run verify` 全绿

交叉评审：只读评审代理（2026-12-18）PASS WITH CHANGES（3 BLOCKER / 6 MAJOR），结论已折进实现：跨屏参与规则、焦点抢占自取消、点击穿透所有权、保存对话框置顶、`overlay_hide` 守卫、JSON 详情。详见 `docs/reviews/T-709-design.md`。

### T-710 启动器整句翻译（浏览器）

**状态**：🚧 实现完成，待交叉评审与真机手测

**目标**：本地词典只覆盖词/短语，整句翻译交给浏览器里的 Google 翻译。

**规格**：`docs/product/features/launcher.md`「整句翻译（浏览器）」
**设计**：`docs/design/features/launcher.md` §1.3.1

**范围**

- 结果顺序：计算 → 应用 → 本地翻译 → 整句翻译 → 搜索引擎。
- 「像句子」（含空白 / 中文句读 / CJK ≥5）且本地词典未命中、长度 ≤300 时出现；单词继续走本地词典。
- `Enter` 打开 `translate.google.com`，方向按输入语言（中→英 / 其他→中），不复制、不显式关浮层。
- 图标：24×24 蓝底 `#1A73E8` + 白色 `文A`，与 Google 搜索 / 百度品牌图标同列。
- 新开关 `translate_web_enabled`（默认开）。

**切片**

1. [x] **T-710a 判定与 URL**
   - `services/translate.rs`：`looks_like_sentence`、`build_google_translate_url`、`MAX_WEB_TRANSLATE_CHARS`；`detect_language` 复用 `is_cjk`
   - `web_translate_visible` 纯函数与表驱动测试
2. [x] **T-710b 查询 / 执行 / 设置**
   - `LauncherKind::TranslateWeb`（`translate-web`）、`Settings.translate_web_enabled`
   - 混合分支插入该行、配额扣除；`execute_web_translate`
3. [x] **T-710c 前端**
   - `GoogleTranslateIcon`、`groupLabel`、`hasMixedTypes`、设置开关；组件与契约测试
4. [x] **T-710d 文档与 verify**
   - product / design launcher、IPC、RELEASE-TEST；`npm run verify` 全绿（350 Rust + 206 前端）
5. [ ] **T-710e 真机手测**
   - 整句英/中两个方向、单词不触发、本地命中不重复、开关关闭、`Ctrl+Enter`

**验收**

- `how are you` / `今天天气怎么样` 出现整句翻译行且浏览器目标语言正确
- `chrome` / `你好` 不出现；本地词典命中时只有本地翻译行
- 关闭「在线翻译」后不再出现；`npm run verify` 全绿

**实现备注**

- 配额：本地翻译按实际命中计位；整句翻译不占 10 条预算，作为额外第 11 行；搜索 `min(3)`；应用至少 3 条。`compute_apps_cap` 纯函数 + 测试。
- 交叉评审：只读评审代理（2026-12-18）PASS WITH CHANGES（1 BLOCKER / 3 MAJOR）。BLOCKER（路径/URL 被当成句子）已修；MAJOR-2（配额盲扣）已按「额外额度」处理；MAJOR-1（多词应用名误伤）与 MAJOR-3（URL 长度）待定，详见 `docs/reviews/T-710-design.md`。

### T-711 Windows 划词回退分段预算

**状态**：🚧 实现完成，待真机验证

**问题**：Windows 预读总预算 80ms 全给 UIA，Ctrl+C 回退只剩几十毫秒；慢机器上钉钉（UIA 不支持）稳定落在 `fallback join timeout, detached`，浮层先弹出并抢走前台，复制落空。

**改动**

- `services/selection.rs`：`HOTKEY_PREFILL_BUDGET` 80 → 150ms；新增 `UIA_READ_SLICE = 30ms`，UIA 只拿切片，回退拿剩下的约 120ms；`uia_slice` 纯函数 + 测试；日志记录切片与剩余预算。
- `platform/focus.rs` / `platform/selection.rs`：`process_name(pid)` 暴露给日志，`[selection] focused` 增加 `process='…'`，便于区分钉钉/Chrome 等焦点控件。
- 文档：product/design 的 global / convert / launcher、RELEASE-TEST。

**验收**

- 慢机器钉钉划词能预填，日志 `fallback done in Xms, text N chars`
- 普通应用预读不变慢（UIA 命中仍是个位数毫秒）
- 未选中时最多 150ms 后显示浮层，剪贴板被还原
- `npm run verify` 全绿（349 Rust）

### T-712 命令编辑器自适应高度

**状态**：✅ 已完成（2026-12-18）

**问题**：设置 → 命令 的「执行内容」固定两行高，长模板只能看到开头。

**改动**

- 行内编辑的 textarea 随内容向下增高：`useLayoutEffect` 里先 `height='auto'` 再取 `scrollHeight`，高度取 `min(scrollHeight, 320px)`；到上限后 `overflow-y-auto` 框内滚动。
- 关闭手动拖拽（`resize-none`），避免拖拽高度被下一次输入覆盖。
- 组件测试给 `scrollHeight` 打桩，覆盖「按内容增高」与「320px 封顶」；product/design 文档同步。

**验收**

- 长模板完整可见，超过约 320px 后框内滚动
- `npm run verify` 全绿（351 Rust + 207 前端）

### T-713 日志轮转与去重

**状态**：✅ 已完成（2026-12-18）

**问题**

- `tauri-plugin-log` 默认 targets 已含 `LogDir`，代码又追加同目录 `Folder`，每行日志写两遍，两个 rotator 还会互相删文件。
- 默认 `max_file_size = 40KB` + `KeepOne`（超限直接删旧文件），日志几小时内就没了；时间戳是 UTC。

**改动**

- `lib.rs`：`.targets([Stdout, Folder])` 覆盖默认值；`max_file_size = 5MB`、`RotationStrategy::KeepSome(3)`、`TimezoneStrategy::UseLocal`。
- 磁盘上限约 20MB；日志保留 3 份归档，时间戳与本地时间一致。
- `docs/design/features/global.md` 记录策略与重复写入的原因。

**验收**

- 日志每行只出现一次；时间戳等于本地时间
- 运行一段时间后 `logs/` 下最多 4 个文件（当前 + 3 份归档），总量 ≤ ~20MB

### T-714 截图首帧悬停闪烁

**状态**：✅ 已完成（2026-12-18）

**问题**：首次截图时先显示整屏，鼠标一动才变成光标所在窗口；复用窗口时还会闪一下上一张截图。

**原因**

- 首帧种子用 `window.innerWidth` 换算，首次创建窗口时 WebView 可能还在 640×480 布局，全屏 resize 后没有重播，高亮停在整屏或错位。
- 视口变化只重算 `hoverWindowsRef`，不重算 `hover`；只有鼠标移动才会修正。
- `ui_ready` 在 `img.decode()` 后立刻发送，新图与高亮这一帧不一定已合成。

**改动**

- 光标按整图比例存（`cursorRef`），新增 `seedHover`；视口变化且未选区、鼠标未动过时重新播种。
- 视口监听改为 `ResizeObserver` + window `resize`；视口 ≤0 时跳过播种。
- `ui_ready` 在 decode 后等一帧（rAF + 32ms 兜底）再发。
- 启动时 `warm_up` 预创建截图窗口，窗口底色固定 `#000`（`background_color`），消除首次截图的 WebView 初始化/首帧白底闪烁。
- 纯函数 `seedHoverRect` + 单测；设计文档同步。

**验收**

- 第一次按 `Alt+A` 即高亮光标所在窗口，不再先整屏再切窗口
- 连续截图不闪上一张
- `npm run verify` 全绿（351 Rust + 209 前端）

### T-715 终端命令导入导出

**状态**：🚧 实现完成，待真机手测

**目标**：用 JSON 文件在不同设备之间迁移 / 备份 / 分享终端命令，不引入账号系统，也不做自动同步。

**规格**：`docs/product/features/commands.md` §导入导出
**设计**：`docs/design/features/commands.md` §9
**评审**：`docs/reviews/T-715-design.md`

**范围**

- 导出：只含 `name` / `template` 的版本化文档（`format` + `version`），明文 UTF-8。
- 导入：整份解析校验；任何非法条目整包拒绝并列出原因；空文件、UTF-16、超大文件给可操作提示。
- 合并策略：保留本地 / 覆盖同名 / 替换全部，每次导入时选择；确认前用最新设置重算。
- 入口冲突：导入前在 PATH 中探测同名可执行文件，预览列出并强制勾选确认。
- 复用 `settings_update` 落库，入口与 PATH 对账不新增写入路径；错误码 `commands.export_failed` / `commands.import_failed` 直传后端文案。

**切片**

1. [x] **T-715a 文档模型与解析**
   - `services/commands_io.rs`：`encode_export` / `parse_import` / 文件读写、1MB/UTF-16/0600
   - 单条校验复用 `validate_custom_commands`，列表级问题一次收集；导入名称折叠空白
   - 导入与前端新增拦截 shell / 解释器入口（`sh`、`bash`、`cmd`、`powershell` 等）；设置加载校验保持兼容
2. [x] **T-715b IPC 与导出读取**
   - `commands_export`（`try_load_settings` 直读，失败报错）、`commands_import_read`
   - `platform::commands::find_executable_in_path` 入口冲突探测 + 单测
3. [x] **T-715c 设置页交互**
   - 命令页「导入命令 / 导出命令」、预览弹层、三种策略、问题清单、入口冲突勾选
   - `mergeImportedCommands` / `previewImportedCommands` / `validateCustomCommandList` 纯函数与测试
4. [x] **T-715d 文档与验证**
   - product / design / IPC / settings / RELEASE-TEST 同步
   - `npm run verify` 全绿（369 Rust + 234 前端）
5. [ ] **T-715e 真机手测**
   - Win 导出 → 新数据目录导入 → `g p` / `g c` 可执行；二次导入无变化
   - 覆盖 / 替换全部、非法/空/超大/UTF-16 文件、50 条上限、入口冲突勾选
   - Linux 导入 Windows 导出的文件

**验收**

- 导出的 JSON 能在另一台设备导入并正常生成入口
- 非法条目整包拒绝且原因逐条可见；空文件不会清空命令
- 入口会覆盖系统命令时必须勾选确认
- `npm run verify` 全绿

**实现备注（2026-12-21）**：交叉评审 general 结论 PASS WITH CHANGES（2 BLOCKER / 8 MAJOR），已修复 PATH 抢占、issues 收集、替换全部语义、导出静默空列表、UTF-16/超大文件、名称规范化等；详见 `docs/reviews/T-715-design.md`。实现复查又修 2 MAJOR（本地遗留 `sh` 卡死导入、1MB 限制先整文件读入）与 6 MINOR（覆盖旧文件权限、导出错误码、replaceAll 计数、PATHEXT、applyImport 守卫、测试缺口）。`settings_update` 返回成功只代表落库，入口/PATH 对账失败走 `settings://changed.errors` 横幅。



