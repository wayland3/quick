# IPC 契约

## 命令

- 命名：Rust 侧 `snake_case`，前端调用同名（`lib/ipc.ts` 封装）
- 返回：统一 `Result<T, AppError>`

### 截图

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `screenshot_payload` | `shot_id`（0 = 当前） | `{ shot_id, png_base64, width, height }` | 截图窗口按 shot_id 拉取图像 |
| `screenshot_ui_ready` | `shot_id` | - | 图像就绪后，后端显示并聚焦窗口 |
| `screenshot_copy` | `shot_id`, `png_base64` | - | 写剪贴板；成功后关闭窗口 |
| `screenshot_save` | `shot_id`, `png_base64`, `path` | - | 写 PNG 文件；成功后关闭窗口 |
| `screenshot_cancel` | `shot_id` | - | 关闭窗口并释放内存 |
| `screenshot_set_modal` | `active` | - | 保存对话框期间暂停失焦取消 |

事件：`screenshot://armed({ shot_id })` 用 `emit_to("screenshot", …)` 只发给截图窗口；窗口首次创建可能错过事件，挂载后主动调 `screenshot_payload` 拉当前图，重复 shot_id 忽略。

`png_base64` 是前端 `canvas.toDataURL('image/png')` 去掉 Data URL 前缀后的内容。4K 截图通常 3–11MB，v1 走 JSON IPC；后续可改为自定义协议（显式 CORS）或分块传输。

## 事件

- 命名：`domain://event` 格式
- 事件**只传 id 与元数据，不传剪贴板内容**
- 典型：`clipboard://changed({ id, kind })`、`app://toast({ level, message })`
- `clipboard://thumb-ready({ id, thumb_path })`：缩略图后台生成完成，前端就地替换该行，不重查列表（T-613）

## 数据结构

核心结构体定义在 `src-tauri/src/models.rs`，前端类型在 `src/lib/ipc.ts`，二者手工对齐。
