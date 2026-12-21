# IPC 契约

## 命令

- 命名：Rust 侧 `snake_case`，前端调用同名（`lib/ipc.ts` 封装）
- 返回：统一 `Result<T, AppError>`

### 截图

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `screenshot_payload` | `shot_id`（0 = 当前） | `{ shot_id, png_base64, width, height, windows, cursor }` | 截图窗口按 shot_id 拉取图像与悬停窗口矩形 |
| `screenshot_ui_ready` | `shot_id` | - | 图像就绪后，后端显示并聚焦窗口 |
| `screenshot_copy` | `shot_id`, `png_base64` | - | 写剪贴板；成功后关闭窗口 |
| `screenshot_save` | `shot_id`, `png_base64`, `path` | - | 写 PNG 文件；成功后关闭窗口 |
| `screenshot_cancel` | `shot_id` | - | 关闭窗口并释放内存 |
| `screenshot_set_modal` | `active` | - | 保存对话框期间暂停失焦取消，并把截图窗口与浮层/详情一起降级为非置顶 |

事件：`screenshot://armed({ shot_id })` 用 `emit_to("screenshot", …)` 只发给截图窗口；窗口首次创建可能错过事件，挂载后主动调 `screenshot_payload` 拉当前图，重复 shot_id 忽略。

`png_base64` 是前端 `canvas.toDataURL('image/png')` 去掉 Data URL 前缀后的内容。4K 截图通常 3–11MB，v1 走 JSON IPC；后续可改为自定义协议（显式 CORS）或分块传输。

`windows` 是截图时刻显示器内的顶层窗口矩形（相对显示器左上角、物理像素，最上层在前），`cursor` 是同一时刻的光标位置；后端枚举失败时为空数组 / `null`，前端降级为纯拖拽。浮层参与冻结画面时，Quick 自己的浮层面板与 `json-detail` 矩形会插在最前面（`windows[0..]`）。字段集合由 `src/lib/contract/ScreenshotPayload.keys.json` 双向校验。

### 贴图

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `pin_create` | `shot_id`, `png_base64`, `x`, `y`, `width`, `height` | `pin_id` | 按裁剪框（相对截图画面、物理像素）创建贴图窗口 |
| `pin_payload` | `pin_id` | `{ pin_id, png_base64, width, height }` | 贴图窗口拉取图像 |
| `pin_ready` | `pin_id` | - | 首帧就绪：释放后端图像并显示窗口 |
| `pin_close` | `pin_id` | - | 关闭贴图 |

`pin_create` 校验 `shot_id` 仍有效；后端用该截图记录的显示器矩形把 `x/y` 换算成绝对物理坐标。

### 启动器

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `launcher_query` | `query`, `limit?`, `fromPrefill?` | `LauncherQueryResult` | `fromPrefill=true` 时不触发计算器 |
| `launcher_execute` | `key`, `keepOpen?` | - | `calc:` 前缀重新求值并复制结果 |

`LauncherKind` 新增 `calc`；计算行 key 为 `calc:<归一化表达式>`。

### 转换

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `convert_query` | `input` | `ConvertQueryResult` | 执行转换；同时记录最近输入供链式重开 |
| `convert_copy` | `value` | - | 写剪贴板 |
| `convert_selection` | `value`（可为 `null`） | - | 前端上报当前高亮结果，供 `Alt+Q` 链式转换 |

`Alt+Q` 的重开走 `OverlayManager::restart_from_hotkey`：不关闭窗口，重新发送 `overlay://shown` + `convert://prefill`，由前端重新挂载面板。详见 `docs/design/features/convert.md`。

### 终端命令导入导出

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `commands_export` | `path` | - | 直接读数据库设置并写导出文件；读取/写入失败返回 `commands.export_failed` |
| `commands_import_read` | `path` | `{ commands, issues, shadowed }` | 读文件、解析、校验并探测入口冲突；不落库 |

`shadowed` 是入口名会覆盖的系统可执行文件（`{ token, path }`），前端要求用户勾选确认。导入落库仍走 `settings_update`，不新增写入路径；错误码 `commands.export_failed` / `commands.import_failed` 的具体 message 由前端直接展示。

## 事件

- 命名：`domain://event` 格式
- 事件**只传 id 与元数据，不传剪贴板内容**
- 典型：`clipboard://changed({ id, kind })`、`app://toast({ level, message })`
- `clipboard://thumb-ready({ id, thumb_path })`：缩略图后台生成完成，前端就地替换该行，不重查列表（T-613）

## 数据结构

核心结构体定义在 `src-tauri/src/models.rs`，前端类型在 `src/lib/ipc.ts`，二者手工对齐。

`Settings` 新增 `custom_commands: CustomCommand[]`（终端命令宏）。读写设置仍走现有 `settings_get` / `settings_update`；入口生成与 PATH 同步属于设置保存的后台副作用。跨设备迁移通过 `commands_export` / `commands_import_read` 读写文件，不引入设置写入新路径。

`Settings` 新增 `calc_enabled: bool`（启动器计算器，默认 true），同样走现有设置 IPC，无数据库迁移（JSON 字段缺失时 serde 补默认）。

`Settings` 新增 `translate_web_enabled: bool`（启动器整句翻译，默认 true）；`LauncherKind` 新增 `translate-web`（`translate-web:{原文}` 按原文重建 Google 翻译 URL）。同样无数据库迁移。
