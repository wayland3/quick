# T-715 命令导入导出 — 设计评审

评审对象：`docs/design/features/commands.md` §9（2026-12-21 初稿）
评审模型：general（只读评审代理）
结论：PASS WITH CHANGES（2 BLOCKER / 8 MAJOR / 4 MINOR），全部折进实现。

## BLOCKER

1. **入口名抢占 PATH**：bin 目录在 PATH 最前，导入 `git` / `npm` 等会生成同名入口并覆盖系统命令。
   → 导入时在 PATH 中探测同名可执行文件（跳过 Quick bin），预览列出 `token → 路径`，必须勾选确认；名称校验新增 shell/解释器保留名（`sh`、`bash`、`cmd`、`powershell` 等，Windows 下 `sh` 还会让 `find_sh()` 递归）。
2. **issues 无法逐条收集**：`validate_custom_commands` 首错即返回。
   → 单条复用原规则；列表级自己遍历收集全部重名与首词大小写冲突，最后再调原函数兜底。

## MAJOR

3. 合并结果未与本地交叉校验 → 前端新增 `validateCustomCommandList`，预览阶段跑整表校验并禁用确认。
4. `replaceAll` 语义与「模板相同不动」矛盾、空文件会清空 → 明确 replaceAll 以文件顺序整体替换；空文件禁用确认。
5. 错误码链路缺失 → 新增 `commands.export_failed` / `commands.import_failed`，`ipc.ts` 直接透传 message。
6. 导出读缓存可能静默导出空列表 → 改为 `try_load_settings()` 直接读库，失败报错。
7. 「导入成功」≠「入口生效」 → 明确返回成功只代表落库，副作用失败走 `settings://changed.errors`，下次启动自愈。
8. 文件层细节 → 读后按实际字节校验 1MB、识别 UTF-16、Unix 0600、确保 `exported_at` 由后端生成。
9. 文档同步缺失 → 同步 product、IPC、RELEASE-TEST、settings 设计。
10. 入口冲突 / 空文件 / 上限手测项 → 补进 RELEASE-TEST 6.2。

## MINOR

- 导入名称折叠词间空白，避免「同名不同字节」。
- 确认前重新 `settings_get`，用最新列表合并。
- 测试补 UTF-16、超大文件、PATH 探测跳过自身 bin、空文件。

## 实现复查（第二轮）

general（只读评审代理）复查实现：无 BLOCKER，2 MAJOR 已修。

1. 前端整表校验会误伤本地遗留的 `sh`，导致任何导入都被卡住 → 整表校验不再检查 shell 保留名；单条校验只拦新增/改名，编辑已有同名命令放行。
2. 1MB 限制先整文件读入，防不住大文件 → 改 `File::open` + `take(MAX+1)`，metadata 只做提前拒绝。
3. 覆盖已有导出文件时 0600 不生效 → open 后显式 `set_permissions`。
4. 导出错误码不完整、解析原因被吞 → `try_load_settings` 返回具体原因，打开失败也映射 `commands.export_failed`。
5. `replaceAll` 的计数全置 0 与 rows 状态不一致 → 按 rows 统计。
6. Windows 只探测固定扩展名、自身 bin 目录比较不处理引号/尾分隔符 → 读 `PATHEXT`，目录比较先 trim。
7. `applyImport` 只靠按钮不渲染来防写入 → 函数内显式拒绝 issues/空文件。
8. 补测试：入口冲突去重与跳过本地、合并后首词大小写冲突、保存失败保留弹层、非 UTF-8、旧配置 `sh`。