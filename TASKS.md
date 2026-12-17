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
