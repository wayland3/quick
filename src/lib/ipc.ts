import { invoke } from '@tauri-apps/api/core';
import type {
  ClipFilter,
  ClipboardDetail,
  ClipboardListResult,
  ConvertQueryResult,
  CustomCommand,
  Settings,
} from './clipboard';
import type { AppIndexRebuildResult, LauncherQueryResult } from './launcher';

/** 热键可用性实测结果（对应 Rust `HotkeyProbeResult`） */
export interface HotkeyProbeResult {
  accelerator: string;
  available: boolean;
  reason: 'available' | 'occupied' | 'invalid';
  message: string;
}

/** 截图窗口拉取的图像数据（对应 Rust `ScreenshotPayload`） */
export interface ScreenshotPayload {
  shot_id: number;
  png_base64: string;
  width: number;
  height: number;
  /** 截图时刻的顶层窗口矩形（显示器内物理像素，最上层在前） */
  windows: ScreenshotRect[];
  /** 截图时刻光标位置（显示器内物理像素） */
  cursor: ScreenshotPoint | null;
}

/** 显示器内物理像素矩形 */
export interface ScreenshotRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 显示器内物理像素点 */
export interface ScreenshotPoint {
  x: number;
  y: number;
}

/** 贴图窗口拉取的图像数据（对应 Rust `PinPayload`） */
export interface PinPayload {
  pin_id: number;
  png_base64: string;
  width: number;
  height: number;
}

/** 命令导入文档（对应 Rust `ImportDocument`） */
export interface CommandsImportDocument {
  /** 已通过单条校验的命令 */
  commands: CustomCommand[];
  /** 条目级问题；非空时整包不可导入 */
  issues: string[];
  /** 入口名会覆盖 PATH 中已有的可执行文件，确认前需要用户显式勾选 */
  shadowed: ShadowedEntry[];
}

/** 会抢占系统同名命令的入口 */
export interface ShadowedEntry {
  token: string;
  path: string;
}

/** 后端错误结构 */
interface AppError {
  code: string;
  message: string;
}

/** 错误码 → 中文 toast 映射 */
const ERROR_MESSAGES: Record<string, string> = {
  'clipboard.busy': '剪贴板暂时被占用，请稍后重试',
  'clipboard.read_failed': '无法读取剪贴板内容',
  'focus.elevated_target': '目标窗口权限较高，无法自动操作',
  'content.too_large': '内容过长（超过 256KB）',
  'hotkey.conflict': '热键已被其他程序占用',
  'hotkey.register_failed': '热键注册失败，请尝试更换',
  'screenshot.capture_failed': '截图失败，请重试',
  'screenshot.unsupported': '当前桌面环境不支持截图，请切换到 X11 会话或使用系统截图工具',
  'screenshot.too_large': '截图数据过大，无法处理',
  'screenshot.save_failed': '保存截图失败',
  'pin.create_failed': '贴图失败，请重试',
  'storage.error': '数据库操作失败',
  'settings.invalid': '设置值不合法',
  'launcher.launch_failed': '无法打开该应用，请确认它仍然安装',
  internal: '发生内部错误，请查看日志',
};

/** 统一错误处理：将后端错误转为中文 toast */
function handleError(err: unknown, command?: string): never {
  if (err && typeof err === 'object' && 'code' in err) {
    const appError = err as AppError;
    // 打开应用失败：后端文案已按原因分类（已卸载 / 无权限 / 无关联程序），直接展示
    if (
      appError.code === 'launcher.launch_failed' &&
      typeof appError.message === 'string' &&
      appError.message
    ) {
      throw new Error(appError.message);
    }
    // 热键探测失败：后端已给出可操作的中文原因，直接展示
    if (
      appError.code === 'hotkey.probe_failed' &&
      typeof appError.message === 'string' &&
      appError.message
    ) {
      throw new Error(appError.message);
    }
    // 设置校验失败：展示具体字段原因（如命令名称重复），而不是泛化提示
    if (
      appError.code === 'settings.invalid' &&
      typeof appError.message === 'string' &&
      appError.message
    ) {
      throw new Error(appError.message);
    }
    // 命令导入导出：后端文案包含具体原因（格式不符、文件过大、写入失败），直接展示
    if (
      (appError.code === 'commands.export_failed' ||
        appError.code === 'commands.import_failed') &&
      typeof appError.message === 'string' &&
      appError.message
    ) {
      throw new Error(appError.message);
    }
    const message = ERROR_MESSAGES[appError.code];
    if (message) {
      throw new Error(message);
    }
    // 未知错误码：记录但不泄露后端 message
    console.error('[ipc] unhandled error code:', appError.code, 'command:', command);
    throw new Error('操作失败，请稍后重试');
  }
  // 非 AppError 异常：不泄露内部细节
  throw new Error('操作失败，请稍后重试');
}

/** 包装 invoke 调用，统一错误处理 */
async function invokeWrapper<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (err) {
    return handleError(err, command);
  }
}

export const ipc = {
  async appPing(): Promise<string> {
    return invokeWrapper<string>('app_ping');
  },

  async autostartEnable(): Promise<void> {
    return invokeWrapper<void>('autostart_enable');
  },

  async autostartDisable(): Promise<void> {
    return invokeWrapper<void>('autostart_disable');
  },

  async autostartIsEnabled(): Promise<boolean> {
    return invokeWrapper<boolean>('autostart_is_enabled');
  },

  async overlayShow(mode: 'launcher' | 'clipboard' | 'convert'): Promise<void> {
    return invokeWrapper<void>('overlay_show', { payload: { mode } });
  },

  async overlayHide(): Promise<void> {
    return invokeWrapper<void>('overlay_hide');
  },

  async overlayResize(height: number, align?: 'top' | 'center'): Promise<void> {
    return invokeWrapper<void>('overlay_resize', { payload: { height, align } });
  },

  async jsonDetailShow(content: string): Promise<void> {
    return invokeWrapper<void>('json_detail_show', { content });
  },

  async jsonDetailHide(dismiss = false): Promise<void> {
    return invokeWrapper<void>('json_detail_hide', { dismiss });
  },

  async jsonDetailContent(): Promise<string | null> {
    return invokeWrapper<string | null>('json_detail_content');
  },

  async jsonDetailMove(dx: number, dy: number): Promise<void> {
    return invokeWrapper<void>('json_detail_move', { dx, dy });
  },

  async hotkeyStatus(): Promise<{
    bindings: Array<{ action: string; accelerator: string }>;
    failed: Array<{ action: string; accelerator: string; code: string }>;
  }> {
    return invokeWrapper('hotkey_status');
  },

  /** 实测某组合键当前是否可用（可用 / 被占用 / 格式无效） */
  async hotkeyProbe(accelerator: string): Promise<HotkeyProbeResult> {
    return invokeWrapper<HotkeyProbeResult>('hotkey_probe', { accelerator });
  },

  async hotkeyRebind(
    action: 'launcher' | 'clipboard' | 'convert' | 'screenshot',
    accelerator: string,
  ): Promise<boolean> {
    return invokeWrapper<boolean>('hotkey_rebind', { action, accelerator });
  },

  async hotkeySuspend(action: 'launcher' | 'clipboard' | 'convert' | 'screenshot'): Promise<void> {
    return invokeWrapper<void>('hotkey_suspend', { action });
  },

  async hotkeyResume(action: 'launcher' | 'clipboard' | 'convert' | 'screenshot'): Promise<void> {
    return invokeWrapper<void>('hotkey_resume', { action });
  },

  async appIndexRebuild(): Promise<AppIndexRebuildResult> {
    return invokeWrapper<AppIndexRebuildResult>('app_index_rebuild');
  },

  async launcherQuery(
    query: string,
    limit?: number,
    fromPrefill?: boolean,
  ): Promise<LauncherQueryResult> {
    return invokeWrapper<LauncherQueryResult>('launcher_query', {
      query,
      limit,
      fromPrefill,
    });
  },

  async launcherExecute(key: string, keepOpen?: boolean): Promise<void> {
    return invokeWrapper<void>('launcher_execute', { key, keepOpen });
  },

  async clipboardList(params: {
    query: string;
    filter: ClipFilter;
    limit: number;
    offset: number;
  }): Promise<ClipboardListResult> {
    return invokeWrapper<ClipboardListResult>('clipboard_list', params);
  },

  async clipboardGet(id: number): Promise<ClipboardDetail> {
    return invokeWrapper<ClipboardDetail>('clipboard_get', { id });
  },

  async clipboardSetPinned(id: number, pinned: boolean): Promise<void> {
    return invokeWrapper<void>('clipboard_set_pinned', { id, pinned });
  },

  async clipboardDelete(id: number, hard: boolean): Promise<void> {
    return invokeWrapper<void>('clipboard_delete', { id, hard });
  },

  async clipboardClear(includePinned: boolean): Promise<void> {
    return invokeWrapper<void>('clipboard_clear', { includePinned });
  },

  async clipboardActivate(id: number, mode: 'paste' | 'copy'): Promise<void> {
    return invokeWrapper<void>('clipboard_activate', { id, mode });
  },

  async clipboardSetRestoreAfterPaste(enabled: boolean): Promise<void> {
    return invokeWrapper<void>('clipboard_set_restore_after_paste', { enabled });
  },

  /** 取当前截图；shotId 传 0 表示「当前这次」 */
  async screenshotPayload(shotId: number): Promise<ScreenshotPayload | null> {
    return invokeWrapper<ScreenshotPayload | null>('screenshot_payload', { shotId });
  },

  async screenshotUiReady(shotId: number): Promise<void> {
    return invokeWrapper<void>('screenshot_ui_ready', { shotId });
  },

  async screenshotCopy(shotId: number, pngBase64: string): Promise<void> {
    return invokeWrapper<void>('screenshot_copy', { shotId, pngBase64 });
  },

  async screenshotSave(shotId: number, pngBase64: string, path: string): Promise<void> {
    return invokeWrapper<void>('screenshot_save', { shotId, pngBase64, path });
  },

  async screenshotCancel(shotId: number): Promise<void> {
    return invokeWrapper<void>('screenshot_cancel', { shotId });
  },

  async screenshotSetModal(active: boolean): Promise<void> {
    return invokeWrapper<void>('screenshot_set_modal', { active });
  },

  /** 把裁剪框（相对截图画面、物理像素）贴到桌面；返回 pin_id */
  async pinCreate(
    shotId: number,
    pngBase64: string,
    x: number,
    y: number,
    width: number,
    height: number,
  ): Promise<number> {
    return invokeWrapper<number>('pin_create', { shotId, pngBase64, x, y, width, height });
  },

  async pinPayload(pinId: number): Promise<PinPayload | null> {
    return invokeWrapper<PinPayload | null>('pin_payload', { pinId });
  },

  async pinReady(pinId: number): Promise<void> {
    return invokeWrapper<void>('pin_ready', { pinId });
  },

  async pinClose(pinId: number): Promise<void> {
    return invokeWrapper<void>('pin_close', { pinId });
  },

  async settingsGet(): Promise<Settings> {
    return invokeWrapper<Settings>('settings_get');
  },

  async settingsUpdate(patch: Partial<Settings>): Promise<Settings> {
    return invokeWrapper<Settings>('settings_update', { patch });
  },

  async settingsReset(): Promise<Settings> {
    return invokeWrapper<Settings>('settings_reset');
  },

  /** 导出终端命令到指定文件（路径来自保存对话框） */
  async commandsExport(path: string): Promise<void> {
    return invokeWrapper<void>('commands_export', { path });
  },

  /** 读取并校验命令导入文件；不落库 */
  async commandsImportRead(path: string): Promise<CommandsImportDocument> {
    return invokeWrapper<CommandsImportDocument>('commands_import_read', { path });
  },

  async appDataDir(): Promise<string> {
    return invokeWrapper<string>('app_data_dir');
  },

  async appDataDirOpen(): Promise<void> {
    return invokeWrapper<void>('app_data_dir_open');
  },

  async convertQuery(input: string): Promise<ConvertQueryResult> {
    return invokeWrapper<ConvertQueryResult>('convert_query', { input });
  },

  async convertCopy(value: string): Promise<void> {
    return invokeWrapper<void>('convert_copy', { value });
  },

  /** 上报当前高亮转换结果，供 Alt+Q 链式转换 */
  async convertSelection(value: string | null): Promise<void> {
    return invokeWrapper<void>('convert_selection', { value });
  },
};
