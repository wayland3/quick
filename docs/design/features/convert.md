# 快速转换设计

> 对应需求：`docs/product/features/convert.md`

## 1. 架构

```
commands/convert.rs    convert_query 命令
services/convert.rs    转换逻辑（纯函数，无状态）
platform/selection.rs  读取选中文本
```

依赖方向：`commands → services → platform`。

## 2. 数据模型

Settings 新增字段：

```rust
pub convert_hotkey: String,              // 默认 "Alt+Q"
pub convert_time_enabled: bool,          // 默认 true
pub convert_md5_enabled: bool,           // 默认 true
pub convert_json_enabled: bool,          // 默认 true
pub convert_timezones: Vec<String>,      // 默认 ["+8", "0"]
```

时区格式：`"+8"`、`"-5"`、`"+5:30"`、`"0"`。

转换结果模型：

```rust
pub struct ConvertItem {
    pub label: String,      // 如 "UTC +8"、"MD5"
    pub value: String,      // 截断显示，复制完整值
    pub group: ConvertGroup, // Time / Md5 / Json
}
```

## 3. IPC 契约

- `convert_query(input) -> ConvertQueryResult`
- `convert_copy(value) -> ()`

划词预填：从隐藏状态按热键时读取选区（Linux 显示后异步、Windows 显示前 150ms 预算：UIA 30ms + 复制回退 120ms），读到后发送 `convert://prefill` 事件；过期结果丢弃，不覆盖用户输入。`convert_query` 的设置读内存 `SettingsCache`，不再每次打开数据库。

### 3.1 热键重启（链式转换）

- `Alt+Q` 不走 toggle：`services/hotkey.rs` 为 Convert 单独分支。
- 已显示（任意模式）时调用 `OverlayManager::restart_from_hotkey`：同模式不隐藏窗口、不重新捕获 `prev_window`；重新定位并发送 `overlay://shown`（App 的 `showCycle` 让 `ConvertPanel` 重新挂载）和 `convert://prefill`；JSON 详情先关闭。
- 重启预填来自 `services/convert_session.rs`：优先前端上报的高亮结果（`convert_selection`），其次最近一次 `convert_query` 的输入。转换面板关闭或切到其他模式时清空。
- 可见状态不读系统选区（前台是浮层自己），只有从 `Hidden` 打开才走划词预填。
- `Hiding`（约 90ms 关闭动画）时热键线程最多等 200ms 再打开，保证「总是打开」。
- `ConvertPanel` 在选中项变化时上报完整 `item.value`，卸载时上报 `null`；空列表时后端回退到最近输入。

## 4. 划词读取

与启动器翻译共用 `services::selection::capture_selected_text(&AppHandle)`。

### 4.1 分层

- `services/selection.rs`：业务策略（trim、截断、Ctrl+C 回退编排）
- `platform/selection.rs`：平台实现（Windows UIA / Linux X11 PRIMARY）

### 4.2 Windows UIA

1. 独立线程 `CoInitializeEx`
2. `GetFocusedElement` 取焦点元素
3. 向上最多 8 层祖先找 `TextPattern`
4. `GetSelection` → `GetText`
5. 超时由调用方给定：热键预读只给 30ms 切片（给回退留时间），超时返回 None，线程在后台自行收尾

### 4.3 Linux X11

读取 PRIMARY selection，500ms 超时。Wayland 原生应用 v1 不支持。

### 4.4 Ctrl+C 回退（可选）

UIA 失败后，若设置开启且满足前置条件（非提权窗口、不在终端黑名单），走 Ctrl+C 回退：

1. 快照剪贴板全格式
2. 发送 Ctrl+C
3. 等待剪贴板变化（350ms）
4. 读取文本
5. 还原剪贴板

预算：热键预读总共 150ms，UIA 最多 30ms，回退拿剩下的约 120ms。回退必须在预算内完成，否则浮层会先弹出并抢走前台，Ctrl+C 落空（日志 `fallback join timeout, detached` → `fallback wait timeout`）。

配套：PasteSuppression 抑制自身监听、paste_guard 互斥、迟到写入复查。

### 4.5 应用覆盖

| 应用 | UIA | 回退 |
|------|-----|------|
| Chrome/Edge | ✅ | - |
| VS Code 编辑器 | ✅ | - |
| Windows Terminal | ✅ | - |
| 钉钉 | ❌ | ✅ |
| Navicat | ❌ | ✅ WM_COPY |
| 管理员窗口 | ❌ | ❌ |

## 5. 转换逻辑

### 5.1 入口

```rust
pub fn convert(input: &str, settings: &Settings) -> ConvertQueryResult
```

按顺序：时间 → MD5 → JSON。空输入返回当前时间快照。

### 5.2 时间转换

识别：
- 10 位秒时间戳、13 位毫秒时间戳
- ISO8601、常见格式（`%Y-%m-%d %H:%M:%S` 等）
- 四位年份（当年 1 月 1 日）

输出：各时区时间 + 秒/毫秒时间戳。

### 5.3 MD5

使用 `md-5` crate，返回十六进制字符串。

### 5.4 JSON 格式化

只接受 object 或 array。三路尝试：

1. 直接解析
2. 清洗后解析（去多余转义、注释、单引号、无引号键、尾部逗号）
3. 从杂质中提取（多起点 `{`/`[` 扫描）

## 6. 前端

### 6.1 浮层与详情

- 主浮层 640×480
- JSON 详情是独立窗口，失焦自动隐藏受 `json_detail_close_on_blur` 控制
- 详情位置优先主浮层右侧，不足时左侧，再不足时重叠
- 关闭按钮调用 `jsonDetailHide(true)`

### 6.2 ConvertPanel

- 首次挂载与划词预填立即查询；只有用户输入变化走 80ms debounce
- `loading` 初值为 `true`：热键唤起时首帧属于「查询进行中」，避免在结果返回前渲染「暂无结果」空态
- 空态渲染条件为 `items.length === 0 && !loading && !error`，查询失败只留页脚错误
- 方向键导航、Enter 复制并关闭、Ctrl+Enter 仅复制
- 点击复制但不关闭

### 6.3 设置页

转换页签：热键录制、三个开关、时区列表增删排序。

## 7. 依赖

```toml
chrono = "0.4"
md-5 = "0.10"
```

Windows 新增 `Win32_UI_Accessibility` feature。

## 8. 测试

- 单元：时间戳/时间字符串解析、JSON 提取、归一化
- 集成：ConvertPanel 空态、开关、键盘导航
- 契约：Settings.keys.json 同步
