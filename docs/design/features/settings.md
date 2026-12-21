# 设置项 — 设计

对应产品文档：`docs/product/features/settings.md`

## 存储

整份设置以一个 JSON 存在 `settings` 表的单条记录里（`services/storage.rs`），不建列。

- 新增字段不会触发迁移；`Settings` 每个字段都带 `#[serde(default)]`，旧 JSON 缺字段自动补默认。
- 已删除字段靠 serde 默认忽略未知键，旧库里残留的老字段不会让读取失败。

## 更新

`commands/settings.rs::settings_update`：

1. 在事务内重读当前值，与 patch 按 key 合并（patch 是任意 JSON 对象，不要求全量）。
2. 反序列化后 `Settings::validate()` 校验，非法直接拒绝，脏值不进事务。
3. 与旧值逐字段比对得出 `changed`，空则直接返回。
4. 按 `changed` 应用副作用，发 `settings://changed`。

用「读-合并-校验-写」单事务，而不是前端发全量：避免并发改两个不同字段时互相覆盖。

## 校验

校验集中在 `Settings::validate`，错误信息是可直接展示的中文：热键格式与重复、TTL 取值、条数上限、blob 预算范围、主题枚举、排除应用名。命令层只负责把 `String` 错误转成 `AppError::SettingsInvalid`。

## 副作用

`apply_side_effects` 只对发生变化的键动作：

- 热键：`rebind` 新键成功才注销旧键；失败记入返回的 `failed`，由事件告知前端，不阻断保存。
- 截图热键与启动器 / 剪贴板 / 转换走同一条链路；`Settings.screenshot_hotkey` 缺省为 `Alt+A`，旧 JSON 自动补默认。
- 开机自启：调用插件，失败只记日志——设置本身仍然保存成功。
- 粘贴后还原：同步到进程内 `PasteOptions`。

副作用失败不回滚设置值：值本身合法，失败是环境问题（键被占用、权限不足），回滚会让用户重试时看不到自己刚改的值。

## 启动同步

`lib.rs` 启动时把存储值向运行时反向同步一次：注册热键、对账自启、同步 `PasteOptions`。外部改动（手工禁用自启、别的程序抢占热键）在下次启动自动校正。

## 终端命令页

「命令」页编辑 `Settings.custom_commands`，走通用 `onUpdate('custom_commands', …)` 保存链路。保存后由 `settings_update` 的 `apply_side_effects` 调用 `services::custom_commands::reconcile` 重建 CLI 入口与 PATH；失败不回滚设置，错误通过 `settings://changed.errors` 提示；首次新增 PATH 通过 `settings://changed.notices` 提示重开终端。导入/导出走 `commands_export` / `commands_import_read`，文件格式、整包拒绝与合并策略见 `docs/design/features/commands.md` §9。

行内编辑器的「执行内容」是自适应高度的 textarea：`useLayoutEffect` 在每次内容变化后先 `height='auto'` 再读 `scrollHeight`，高度取 `min(scrollHeight, 320px)`；到上限后靠 `overflow-y-auto` 在框内滚动。关掉手动拖拽（`resize-none`），避免拖拽高度被下一次输入覆盖。jsdom 没有布局，组件测试用 `Object.defineProperty` 给 `scrollHeight` 打桩验证高度计算。

## 常规页划词说明

`SettingsPanel` 的 `GeneralTab` 底部渲染「划词读取说明」区块：

- 上方是「划词读取增强」开关（`selection_copy_fallback`，默认开），走通用 `onUpdate('selection_copy_fallback', …)` 设置保存链路，无独立 IPC
- 下方静态文案 4 条（VS Code 无障碍、终端 TUI Shift 选择、增强模式适用范围、只影响预填）

放在常规页而不是单独页签，是因为开关与说明强关联；用户排查「划词没反应」时第一眼能在设置里看到原因与逃生口（关掉增强）。回退的实现机制见 `docs/design/features/convert.md` §4.4。

## 转换页 JSON 详情

转换页的 `json_detail_close_on_blur` 经通用 `onUpdate` 保存；JSON 详情的失焦策略由后端窗口焦点复查在事件发生时读取设置，见 `docs/design/features/convert.md` §6.1。主动关闭与结果切换不读取该设置。

## 关于页

### 已实现：数据目录显示与打开

`commands/mod.rs` 提供两个命令：

- `app_data_dir`：优先取运行时 `DbPath` 的父目录，保证显示的就是实际使用位置；未就绪才回退 `dirs::data_dir()/quick`。
- `app_data_dir_open`：走 `tauri-plugin-opener`，交给系统文件管理器。
