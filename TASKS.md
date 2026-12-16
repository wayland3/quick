# 任务清单

## 当前焦点

### T-701 截图（区域选择 + 标注 + 保存）

**状态**：🚧 设计评审中（2026-12-16）

**目标**：热键 → 冻结画面 → 拖拽选区 → 标注 → 复制 / 另存为，交互参考 Snipaste。

**规格**：`docs/product/features/screenshot.md`
**设计**：`docs/design/features/screenshot.md`
**设计评审**：`docs/reviews/T-701-design.md`

**范围（v1）**

- Windows 10/11 + Linux X11
- 区域选择：拖拽、移动、8 向缩放；标注开始后锁定选区
- 标注：矩形、椭圆、箭头、画笔、文字、马赛克；撤销 / 重做；颜色 / 线宽
- 复制到剪贴板（自动进入剪贴板历史）、另存为 PNG
- 热键可改绑，默认 `Alt+A`

**不做（后置）**

- Wayland（需要 xdg-desktop-portal）
- macOS
- 贴图（置顶显示）
- OCR、窗口自动识别、滚动截图
- Windows 跨显示器选区（v1 只截鼠标所在显示器）

**切片**

1. [ ] **T-701a 采集 + 选区 + 复制**
   - `platform/screenshot.rs`（Windows GDI / Linux X11）
   - `screenshot` 独立窗口 + 选区交互 + 复制
   - 验收：热键后画面冻结，可框选，`Enter` 复制后能粘贴，`Esc` 无残留窗口
2. [ ] **T-701b 标注**
   - 矩形 / 椭圆 / 箭头 / 画笔 / 文字
   - 撤销 / 重做、颜色、线宽
   - 验收：标注随选区导出，撤销栈正确，高 DPI 下线条清晰
3. [ ] **T-701c 保存 + 马赛克 + 设置**
   - 马赛克、另存为、设置页热键、文档同步
   - 验收：`Ctrl+S` 保存的 PNG 与预览一致；`Alt+A` 可改绑；`npm run verify` 全绿

**依赖**

- 新增 `x11rb`（已在 Cargo.lock）、`base64`、`tauri-plugin-dialog` + `@tauri-apps/plugin-dialog`；理由见设计文档 §12。
- 需要恢复本文件作为进度源（`AGENTS.md` §8 要求），后续任务继续在此登记。

**实现备注**

- 暂无
