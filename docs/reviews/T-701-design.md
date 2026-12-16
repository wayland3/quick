# T-701 截图 — 设计评审

**任务**：T-701 截图（区域选择 + 标注 + 保存）
**评审级别**：L2（跨 `platform/` Win32/X11、新窗口、新 IPC、新依赖）
**设计文档**：`docs/design/features/screenshot.md`
**产品文档**：`docs/product/features/screenshot.md`
**日期**：2026-12-16

## 改动文件

- `src-tauri/src/platform/screenshot.rs`（新增）
- `src-tauri/src/platform/focus.rs`（新增 `cursor_monitor_rect`，取完整显示器矩形）
- `src-tauri/src/platform/mod.rs`（注册）
- `src-tauri/src/services/screenshot.rs`（新增）
- `src-tauri/src/services/mod.rs`（注册）
- `src-tauri/src/commands/screenshot.rs`（新增）
- `src-tauri/src/commands/mod.rs`、`src-tauri/src/lib.rs`（注册命令 / 窗口 / 热键）
- `src-tauri/src/services/hotkey.rs`（`HotkeyAction::Screenshot` 与独立派发分支）
- `src-tauri/src/models.rs`（`Settings.screenshot_hotkey`）
- `src-tauri/src/error.rs`（截图错误码）
- `src-tauri/tauri.conf.json`（无改动）、`src-tauri/capabilities/default.json`（窗口权限）
- `src/App.tsx`、`src/windows/ScreenshotOverlay.tsx`（新增）、`src/lib/screenshot.ts`（新增）、`src/lib/ipc.ts`
- `src/windows/SettingsPanel.tsx`（截图热键行）
- `docs/**`、`README.md`、`TASKS.md`

## 模块交互

```
hotkey → services::screenshot::start
       → platform::screenshot::capture
       → services::screenshot（临时 PNG + 窗口）
       → commands::screenshot_copy / screenshot_save / screenshot_cancel
       → platform::clipboard::write_clipboard_content
```

## 错误处理

- 采集失败 / Wayland：`AppError::ScreenshotCapture` / `ScreenshotUnsupported`，系统通知 + 日志。
- 剪贴板占用：保留窗口，toast 提示重试。
- 保存失败：保留窗口，toast 说明原因。
- 临时文件清理失败：只记日志。

## 测试策略

- Rust：BGRA→RGBA、base64、X11 像素解包、显示器完整矩形。
- 前端：选区归一化/夹取、坐标换算、工具栏位置、撤销/重做、键盘。
- 手测：Win11 100/150/200%、双屏；X11 GNOME/KDE；Wayland 提示；记事本/Chrome/VS Code。

## 自检

- [x] 是否新增依赖？→ 是：`x11rb`（已在锁中）、`base64`、`tauri-plugin-dialog`；已在设计文档 §12 说明，需要用户知悉
- [ ] 是否改目录结构？→ 否
- [x] 是否改 IPC 契约？→ 是：新增 5 个命令，更新 `ipc.ts` 与契约测试
- [x] 是否涉及 Win32 边界？→ 是：GDI 采集，按 `tauri-win32` 技能模板处理 RAII / 错误映射 / 线程
- [x] 是否需要 ADR？→ 新依赖与「前端合成 + base64」属于方案选择，先在设计文档记录；若评审要求再补 ADR

## 最大风险

1. Windows 多显示器混合 DPI：v1 只截光标所在屏，避免跨屏逻辑/物理坐标错位。
2. X11 `GetImage` 的像素解包依赖 visual mask，需用合成数据单测 + 真机手测。
3. 4K 截图 base64 IPC 体积偏大；v1 接受，后续可改临时文件/分块。
4. 截图窗口的 Tauri/X11 全屏定位在不同 WM 下行为不一致，需 GNOME/KDE 手测。

## 交叉评审记录

**评审模型**：GLM-5.4　**结论**：FAIL（3 条，均已修订设计）

### 已采纳

1. **全屏覆盖与窗口生命周期**（BLOCKER）
   - 改用 `set_fullscreen_on_monitor(PhysicalPosition(monitor.x, monitor.y))`，关闭只 `hide()`；不再「先 `set_position` 再 `set_fullscreen`」。
   - 新增 `HideReason::Screenshot`：立即隐藏、状态回 `Hidden`、不恢复焦点；恢复目标在隐藏前取。
   - `ScreenshotManager.active` 拦截其他热键、单实例回调与 `show_inner`。
   - 失焦取消（150ms 确认），保存对话框期间用 `screenshot_set_modal` 暂停。
   - 窗口与页面根背景 `#000`，避免超时兜底白屏。
2. **缩放的唯一来源**（BLOCKER）
   - 后端不再返回 `scale`；前端只用 `devicePixelRatio`。
   - 冻结图 CSS 尺寸固定为 `width/dpr × height/dpr`。
   - 裁剪契约：`start = round(x·dpr)`、`size = round((x+w)·dpr) − start`。
   - 导出前校验 `|innerWidth·dpr − width| ≤ 1`，不等则要求重新截图。
3. **事实修正**（NONBLOCK）
   - `x11rb` 显式开 `image` + `randr`。
   - `base64` 用锁文件已有的 0.23。
   - 补全热键接入的 6 处；Screenshot 分支放在 `SelectionPermit` 之前。
   - 锁定规则改为 `shapes.length > 0 || 文字编辑中`。
   - Windows 采集用 `CreateDIBSection` + `BitBlt`。
   - 测试补充状态机表驱动与混合 DPI 手测。

### 未采纳

- 自定义 scheme + `fetch`/`Blob` 或 asset + `crossOrigin`：能力更强，但要额外协议/临时文件/scope，v1 保持 data URL。已记录在设计的 §4 与后置项。
- `screenshot_copy/save` 改用 raw body IPC：同理，v1 保持 base64，已设 32MB 上限。
