import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';
import { ipc } from '../lib/ipc';
import type { CommandsImportDocument, HotkeyProbeResult } from '../lib/ipc';
import type { CustomCommand, Settings } from '../lib/clipboard';
import {
  MAX_COMMAND_NAME_LENGTH,
  MAX_COMMAND_TEMPLATE_BYTES,
  MAX_CUSTOM_COMMANDS,
  mergeImportedCommands,
  normalizeCommandName,
  upsertCustomCommand,
  validateCustomCommand,
  validateCustomCommandList,
} from '../lib/commands';
import type { ImportMergeResult, ImportRowStatus, ImportStrategy } from '../lib/commands';
import { HotkeyRecorder } from '../components/HotkeyRecorder';

type SettingsTab =
  | 'general'
  | 'launcher'
  | 'commands'
  | 'hotkeys'
  | 'clipboard'
  | 'convert'
  | 'privacy'
  | 'about';

const TABS: { id: SettingsTab; label: string }[] = [
  { id: 'general', label: '常规' },
  { id: 'launcher', label: '启动器' },
  { id: 'commands', label: '命令' },
  { id: 'hotkeys', label: '热键' },
  { id: 'clipboard', label: '剪贴板' },
  { id: 'convert', label: '转换' },
  { id: 'privacy', label: '隐私' },
  { id: 'about', label: '关于' },
];

/** 设置页内的键位/配置名样式 */
const KEYCAP_CLASS =
  'mx-1 rounded-sm border border-[var(--border)] bg-[var(--surface)] px-1 py-0.5 font-mono text-[11px] text-[var(--text)]';

export function SettingsPanel() {
  const [activeTab, setActiveTab] = useState<SettingsTab>('general');
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    ipc.settingsGet()
      .then(setSettings)
      .catch((err) => setError(String(err)));
  }, []);

  // 设置保存后的副作用结果（失败 / 提醒）只通过事件上报，
  // 设置窗口需要自己展示，否则用户只看到保存成功。
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    listen<{ errors?: string[]; notices?: string[] }>('settings://changed', (event) => {
      const errors = event.payload?.errors ?? [];
      if (errors.length > 0) {
        setError(errors.join('；'));
      }
      const notices = event.payload?.notices ?? [];
      if (notices.length > 0) {
        setNotice(notices.join('；'));
      }
    })
      .then((stop) => {
        unlisten = stop;
      })
      .catch(() => undefined);
    return () => {
      unlisten?.();
    };
  }, []);

  const updateSetting = async <K extends keyof Settings>(
    key: K,
    value: Settings[K],
  ): Promise<SettingsUpdateResult> => {
    if (!settings) return { ok: false, message: '设置尚未加载' };
    
    setError(null);
    setNotice(null);
    
    try {
      const updated = await ipc.settingsUpdate({ [key]: value });
      setSettings(updated);
      return { ok: true };
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      setError(message);
      return { ok: false, message };
    }
  };

  if (!settings) {
    return (
      <div className="flex h-full items-center justify-center">
        <div className="text-slate-400">加载中...</div>
      </div>
    );
  }

  return (
    <div className="flex h-full bg-[var(--bg)]">
      {/* 左侧导航：细线分隔，选中项左侧靛蓝竖线 */}
      <nav className="flex w-[200px] flex-none flex-col border-r border-[var(--border)] p-6">
        <h1
          className="mb-8 text-lg text-[var(--text)]"
          style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
        >
          设置
        </h1>
        {TABS.map((tab) => (
          <button
            key={tab.id}
            onClick={() => setActiveTab(tab.id)}
            className={`relative mb-1 px-4 py-2.5 text-left text-sm transition-colors ${
              activeTab === tab.id
                ? 'text-[var(--accent)] font-medium'
                : 'text-[var(--text-muted)] hover:text-[var(--text)]'
            }`}
          >
            {activeTab === tab.id && (
              <span
                className="absolute left-0 top-2 bottom-2 w-[2px] rounded-full"
                style={{ background: 'var(--accent)' }}
              />
            )}
            {tab.label}
          </button>
        ))}
      </nav>

      {/* 右侧内容 */}
      <div className="flex flex-1 flex-col overflow-y-auto p-10">
        {error && (
          <div className="mb-6 border-l-2 border-[var(--danger)] px-4 py-3 text-sm text-[var(--danger)]">
            {error}
          </div>
        )}

        {notice && (
          <div className="mb-6 border-l-2 border-[var(--accent)] bg-[var(--surface)] px-4 py-3 text-sm text-[var(--text)]">
            {notice}
          </div>
        )}

        {activeTab === 'general' && (
          <GeneralTab settings={settings} onUpdate={updateSetting} />
        )}
        {activeTab === 'launcher' && (
          <LauncherTab settings={settings} onUpdate={updateSetting} />
        )}
        {activeTab === 'commands' && (
          <CommandsTab settings={settings} onUpdate={updateSetting} />
        )}
        {activeTab === 'hotkeys' && (
          <HotkeysTab settings={settings} onUpdate={updateSetting} />
        )}
        {activeTab === 'clipboard' && (
          <ClipboardTab settings={settings} onUpdate={updateSetting} />
        )}
        {activeTab === 'convert' && (
          <ConvertTab settings={settings} onUpdate={updateSetting} />
        )}
        {activeTab === 'privacy' && (
          <PrivacyTab />
        )}
        {activeTab === 'about' && <AboutTab />}
      </div>
    </div>
  );
}

function GeneralTab({
  settings,
  onUpdate,
}: {
  settings: Settings;
  onUpdate: <K extends keyof Settings>(key: K, value: Settings[K]) => void;
}) {
  const [confirmReset, setConfirmReset] = useState(false);

  const handleReset = async () => {
    if (!confirmReset) {
      setConfirmReset(true);
      return;
    }
    
    try {
      await ipc.settingsReset();
      setConfirmReset(false);
    } catch (err) {
      console.error('恢复默认失败:', err);
    }
  };

  return (
    <div className="max-w-[560px]">
      <h2
        className="mb-8 text-base text-[var(--text)]"
        style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
      >
        常规设置
      </h2>
      
      <div className="space-y-8">
        {/* 开机自启 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">开机自启</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              启动时自动运行 Quick
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.autostart}
              onChange={(e) => onUpdate('autostart', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* 主题 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">主题</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              选择界面配色方案
            </div>
          </div>
          <select
            value={settings.theme}
            onChange={(e) => onUpdate('theme', e.target.value as Settings['theme'])}
            className="rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-sm text-[var(--text)] focus:border-[var(--accent)] focus:outline-none"
          >
            <option value="system">跟随系统</option>
            <option value="light">浅色</option>
            <option value="dark">深色</option>
          </select>
        </div>

        {/* 恢复默认 */}
        <div className="border-t border-[var(--border)] pt-8">
          <div className="mb-3 text-sm font-medium text-[var(--text)]">恢复默认设置</div>
          <div className="mb-4 text-xs text-[var(--text-muted)]">
            将所有设置恢复为默认值（不影响剪贴板历史）
          </div>
          <button
            onClick={handleReset}
            className="text-sm text-[var(--danger)] underline underline-offset-4 hover:opacity-80"
          >
            {confirmReset ? '确认恢复' : '恢复默认'}
          </button>
          {confirmReset && (
            <button
              onClick={() => setConfirmReset(false)}
              className="ml-4 text-sm text-[var(--text-muted)] hover:text-[var(--text)]"
            >
              取消
            </button>
          )}
        </div>

        {/* 划词读取：Ctrl+C 回退开关 + 兼容性说明 */}
        <div className="border-t border-[var(--border)] pt-8">
          <div className="mb-3 text-sm font-medium text-[var(--text)]">划词读取说明</div>
          <div className="flex items-start justify-between gap-6">
            <div className="flex-1">
              <div className="text-sm font-medium text-[var(--text)]">划词读取增强</div>
              <div className="mt-1 text-xs text-[var(--text-muted)]">
                无障碍读不到选区时，自动模拟 Ctrl+C 复制并读取，随后还原剪贴板
              </div>
            </div>
            <label className="relative inline-flex cursor-pointer items-center">
              <input
                type="checkbox"
                aria-label="划词读取增强"
                checked={settings.selection_copy_fallback}
                onChange={(e) => onUpdate('selection_copy_fallback', e.target.checked)}
                className="peer sr-only"
              />
              <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
            </label>
          </div>
          <ul className="mt-4 list-disc space-y-2 pl-4 text-xs leading-5 text-[var(--text-muted)]">
            <li>
              VS Code：默认不向系统暴露编辑器选区。需要设置一次以开启无障碍模式
              <kbd className={KEYCAP_CLASS}>
                Shift+Alt+F1
              </kbd>
            </li>
            <li>
              终端里的 TUI（如 opencode）：普通拖拽会被应用接管，终端没有选区。按住
              <kbd className={KEYCAP_CLASS}>
                Shift
              </kbd>
              选择后再按快捷键。
            </li>
            <li>
              增强模式读取钉钉等不暴露选区的应用；不会在终端与 VS Code
              等内嵌终端中触发，避免中断正在运行的命令。
            </li>
            <li>以上限制只影响划词预填，手动输入不受影响。</li>
          </ul>
        </div>
      </div>
    </div>
  );
}

/** 启动器设置 Tab */
function LauncherTab({
  settings,
  onUpdate,
}: {
  settings: Settings;
  onUpdate: <K extends keyof Settings>(key: K, value: Settings[K]) => void;
}) {
  return (
    <div className="max-w-[560px]">
      <h2
        className="mb-8 text-base text-[var(--text)]"
        style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
      >
        启动器设置
      </h2>
      
      <div className="space-y-8">
        {/* 计算器 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">计算器</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              输入算式时在启动器中显示计算结果
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              aria-label="计算器"
              checked={settings.calc_enabled}
              onChange={(e) => onUpdate('calc_enabled', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* 翻译 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">本地翻译</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              在启动器中显示本地词典翻译结果
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.translate_enabled}
              onChange={(e) => onUpdate('translate_enabled', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* 在线翻译 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">在线翻译</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              整句翻译时在浏览器中打开 Google 翻译（只在输入像句子时出现）
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              aria-label="在线翻译"
              checked={settings.translate_web_enabled}
              onChange={(e) => onUpdate('translate_web_enabled', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* 搜索兜底 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">搜索兜底</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              在启动器中显示搜索引擎快捷入口
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.search_enabled}
              onChange={(e) => onUpdate('search_enabled', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* 应用搜索条数 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">应用搜索条数</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              启动器中显示的应用数量（3-10）
            </div>
          </div>
          <LauncherAppLimitInput settings={settings} onUpdate={onUpdate} />
        </div>

        {/* 搜索引擎列表 */}
        {settings.search_enabled && (
          <div className="border-t border-[var(--border)] pt-8">
            <div className="mb-3 text-sm font-medium text-[var(--text)]">搜索引擎</div>
            <div className="mb-4 text-xs text-[var(--text-muted)]">
              启动器中的搜索快捷入口（最多 3 个）
            </div>
            <SearchEngineList
              engines={settings.search_engines}
              onChange={(engines) => onUpdate('search_engines', engines)}
            />
          </div>
        )}
      </div>
    </div>
  );
}

/** 一次设置保存的结果；`message` 用于把后端错误就近展示 */
type SettingsUpdateResult = { ok: true } | { ok: false; message: string };

/** 命令行的编辑态：null 表示所有行都是展示态 */
type CommandEditState =
  | { kind: 'existing'; index: number }
  | { kind: 'new' }
  | null;

/** 导入预览弹窗的状态；null 表示未打开 */
interface ImportDialogState {
  document: CommandsImportDocument;
  strategy: ImportStrategy;
  /** 用户已确认「入口会覆盖系统命令」 */
  acknowledged: boolean;
  /** 合并后列表级校验失败或 settings_update 失败 */
  error: string | null;
}

const COMMAND_INPUT_CLASS =
  'w-full rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-sm text-[var(--text)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)] focus:outline-none';

/** 执行内容输入框自动增高的上限（px）：超过后在框内滚动，避免撑爆设置页 */
const COMMAND_TEMPLATE_MAX_HEIGHT = 320;

const COMMAND_MONO_STYLE = {
  fontFamily: "'JetBrains Mono', 'Cascadia Mono', Consolas, monospace",
} as const;

/** 终端命令宏设置 Tab */
function CommandsTab({
  settings,
  onUpdate,
}: {
  settings: Settings;
  onUpdate: <K extends keyof Settings>(
    key: K,
    value: Settings[K],
  ) => Promise<SettingsUpdateResult>;
}) {
  const commands = settings.custom_commands;
  const [editing, setEditing] = useState<CommandEditState>(null);
  const [draft, setDraft] = useState<CustomCommand>({ name: '', template: '' });
  /** 编辑行下方的校验/保存错误 */
  const [error, setError] = useState<string | null>(null);
  /** 列表级错误（删除失败、达到上限） */
  const [listError, setListError] = useState<string | null>(null);
  /** 有请求在途时锁住列表操作，避免异步更新期间下标错位 */
  const [pending, setPending] = useState(false);
  /** 导入预览弹窗；null 表示未打开 */
  const [importState, setImportState] = useState<ImportDialogState | null>(null);
  /** 导入导出 IO 在途（选文件、读写文件、应用导入） */
  const [ioPending, setIoPending] = useState(false);

  const editingIndex = editing?.kind === 'existing' ? editing.index : null;
  const atLimit = commands.length >= MAX_CUSTOM_COMMANDS;

  /** 进入/切换编辑：同一时刻只允许一行，切换会丢弃未保存的草稿 */
  const beginEdit = (index: number) => {
    if (pending || ioPending) return;
    const command = commands[index];
    if (!command) return;
    setEditing({ kind: 'existing', index });
    setDraft({ name: command.name, template: command.template });
    setError(null);
    setListError(null);
  };

  const beginCreate = () => {
    if (pending || ioPending || editing?.kind === 'new') return;
    if (atLimit) {
      setListError(`自定义命令最多 ${MAX_CUSTOM_COMMANDS} 条`);
      return;
    }
    setEditing({ kind: 'new' });
    setDraft({ name: '', template: '' });
    setError(null);
    setListError(null);
  };

  const cancelEdit = () => {
    setEditing(null);
    setDraft({ name: '', template: '' });
    setError(null);
  };

  /** 修改草稿时清掉上一次的错误，避免旧提示挂在新内容上 */
  const changeDraft = (next: CustomCommand) => {
    setDraft(next);
    setError(null);
  };

  const save = async () => {
    if (pending || ioPending) return;
    const next: CustomCommand = {
      name: normalizeCommandName(draft.name),
      // 模板保留用户原始换行与缩进，只有纯空白会被判空
      template: draft.template,
    };
    const reason = validateCustomCommand(commands, next, editingIndex);
    if (reason) {
      setError(reason);
      return;
    }
    if (editingIndex === null && atLimit) {
      setError(`自定义命令最多 ${MAX_CUSTOM_COMMANDS} 条`);
      return;
    }

    setPending(true);
    const result = await onUpdate(
      'custom_commands',
      upsertCustomCommand(commands, next, editingIndex),
    );
    setPending(false);
    if (!result.ok) {
      // 保存失败时保留草稿，用户不必重敲
      setError(result.message);
      return;
    }
    cancelEdit();
  };

  const remove = async (index: number) => {
    if (pending || ioPending) return;
    if (editing !== null) cancelEdit();
    setListError(null);
    setPending(true);
    const result = await onUpdate(
      'custom_commands',
      commands.filter((_, itemIndex) => itemIndex !== index),
    );
    setPending(false);
    if (!result.ok) setListError(result.message);
  };

  /** 编辑中禁止导入导出，避免导入替换列表时丢失未保存草稿 */
  const ioLocked = pending || ioPending || editing !== null;
  const canExport = commands.length > 0;

  const exportCommands = async () => {
    if (ioLocked) return;
    setListError(null);
    setIoPending(true);
    try {
      const path = await saveDialog({
        title: '导出终端命令',
        defaultPath: defaultCommandsFileName(),
        filters: [{ name: 'JSON', extensions: ['json'] }],
      });
      if (!path) return;
      await ipc.commandsExport(path);
    } catch (err) {
      setListError(err instanceof Error ? err.message : String(err));
    } finally {
      setIoPending(false);
    }
  };

  const beginImport = async () => {
    if (ioLocked) return;
    setListError(null);
    setIoPending(true);
    try {
      const selected = await openDialog({
        title: '导入终端命令',
        multiple: false,
        directory: false,
        filters: [{ name: 'JSON', extensions: ['json'] }],
      });
      if (typeof selected !== 'string') return;
      const document = await ipc.commandsImportRead(selected);
      setImportState({ document, strategy: 'keepLocal', acknowledged: false, error: null });
    } catch (err) {
      setListError(err instanceof Error ? err.message : String(err));
    } finally {
      setIoPending(false);
    }
  };

  const changeImportStrategy = (strategy: ImportStrategy) => {
    setImportState((current) =>
      current ? { ...current, strategy, acknowledged: false, error: null } : current,
    );
  };

  const acknowledgeShadowing = (acknowledged: boolean) => {
    setImportState((current) => (current ? { ...current, acknowledged } : current));
  };

  const closeImport = () => {
    if (ioPending) return;
    setImportState(null);
  };

  const applyImport = async () => {
    if (!importState || ioPending) return;
    // 整包拒绝与空文件的硬门槛：不依赖「确认按钮不渲染」这一层 UI
    if (importState.document.issues.length > 0) return;
    if (importState.document.commands.length === 0) return;
    setIoPending(true);
    try {
      // 弹层停留期间设置可能已变化：用最新值重算，避免基于过期列表合并
      const latest = await ipc.settingsGet();
      const merged = mergeImportedCommands(
        latest.custom_commands,
        importState.document.commands,
        importState.strategy,
      );
      const listIssue = validateCustomCommandList(merged.commands);
      if (listIssue) {
        setImportState((current) => (current ? { ...current, error: listIssue } : current));
        return;
      }
      const result = await onUpdate('custom_commands', merged.commands);
      if (!result.ok) {
        setImportState((current) =>
          current ? { ...current, error: result.message } : current,
        );
        return;
      }
      setImportState(null);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      setImportState((current) => (current ? { ...current, error: message } : current));
    } finally {
      setIoPending(false);
    }
  };

  return (
    <div className="max-w-[560px]">
      <h2
        className="mb-4 text-base text-[var(--text)]"
        style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
      >
        终端命令
      </h2>

      <p className="mb-6 text-xs leading-5 text-[var(--text-muted)]">
        配置后，在终端里直接输入名称即可执行，例如输入 <code>g c</code> 执行模板
        <code>git add . && git commit -m &quot;$&#123;1:-feat&#125;&quot;</code>。
        模板由 POSIX sh 执行，额外参数通过 <code>$1</code>、<code>$@</code> 传入；
        子命令按最长名称匹配。首次使用会提示重新打开终端，之后增删改命令无需重启。
      </p>

      <div className="mb-9 flex items-start justify-between gap-4 rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-2.5">
        <div className="min-w-0">
          <div className="text-sm font-medium text-[var(--text)]">导入 / 导出</div>
          <div className="mt-1 text-xs leading-5 text-[var(--text-muted)]">
            用 JSON 文件在设备之间迁移命令。文件是明文，可能包含 token 等信息；
            命令会在终端执行任意 shell 代码，只导入你信任的文件。
          </div>
        </div>
        <div className="flex flex-none items-center gap-2">
          <button
            onClick={() => void beginImport()}
            disabled={ioLocked}
            title={editing !== null ? '先保存或取消当前编辑' : undefined}
            className="rounded-sm border border-[var(--border)] px-2.5 py-1 text-xs text-[var(--text-muted)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text)] disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:border-[var(--border)] disabled:hover:text-[var(--text-muted)]"
          >
            导入命令
          </button>
          <button
            onClick={() => void exportCommands()}
            disabled={ioLocked || !canExport}
            title={
              editing !== null
                ? '先保存或取消当前编辑'
                : !canExport
                  ? '当前没有命令可导出'
                  : undefined
            }
            className="rounded-sm border border-[var(--border)] px-2.5 py-1 text-xs text-[var(--text-muted)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text)] disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:border-[var(--border)] disabled:hover:text-[var(--text-muted)]"
          >
            导出命令
          </button>
        </div>
      </div>

      <div className="space-y-9">
        <div>
          <div className="mb-3 flex items-center justify-between">
            <div className="text-sm font-medium text-[var(--text)]">命令列表</div>
            <div className="text-xs text-[var(--text-muted)]">
              {commands.length} / {MAX_CUSTOM_COMMANDS}
            </div>
          </div>

          <div className="space-y-2">
            {commands.length === 0 && editing === null && (
              <div className="rounded-sm border border-dashed border-[var(--border)] px-3 py-4 text-center text-xs text-[var(--text-muted)]">
                还没有命令。点击下方「新增命令」开始配置。
              </div>
            )}
            {commands.map((command, index) => {
              if (editing?.kind === 'existing' && editing.index === index) {
                return (
                  <CommandEditor
                    key={`edit-${index}`}
                    value={draft}
                    error={error}
                    autoFocus
                    pending={pending}
                    onChange={changeDraft}
                    onSave={save}
                    onCancel={cancelEdit}
                  />
                );
              }
              return (
                <div
                  key={`row-${index}`}
                  className="flex items-start justify-between gap-3 rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-2"
                >
                  <div className="min-w-0">
                    <div
                      className="text-sm text-[var(--text)]"
                      style={COMMAND_MONO_STYLE}
                    >
                      {command.name}
                    </div>
                    <div className="mt-1 break-all text-xs text-[var(--text-muted)]">
                      {command.template}
                    </div>
                  </div>
                  <div className="flex flex-none items-center gap-1">
                    <button
                      onClick={() => beginEdit(index)}
                      disabled={pending || ioPending}
                      aria-label={`编辑 ${command.name}`}
                      className="rounded px-1.5 py-0.5 text-xs text-[var(--text-muted)] hover:bg-[var(--surface-active)] disabled:cursor-not-allowed disabled:opacity-50"
                      title="编辑"
                    >
                      编辑
                    </button>
                    <button
                      onClick={() => remove(index)}
                      disabled={pending || ioPending}
                      aria-label={`删除 ${command.name}`}
                      className="rounded px-1.5 py-0.5 text-xs text-[var(--text-muted)] hover:text-[var(--danger)] disabled:cursor-not-allowed disabled:opacity-50"
                      title="删除"
                    >
                      ✕
                    </button>
                  </div>
                </div>
              );
            })}
            {editing?.kind === 'new' && (
              <CommandEditor
                value={draft}
                error={error}
                autoFocus
                pending={pending}
                onChange={changeDraft}
                onSave={save}
                onCancel={cancelEdit}
              />
            )}
            {listError && <div className="text-xs text-[var(--danger)]">{listError}</div>}
            <button
              onClick={beginCreate}
              disabled={atLimit || pending || ioPending}
              title={atLimit ? `最多 ${MAX_CUSTOM_COMMANDS} 条命令` : undefined}
              className="w-full rounded-sm border border-dashed border-[var(--border)] px-3 py-2 text-xs text-[var(--text-muted)] transition-colors hover:border-[var(--accent)] hover:text-[var(--text)] disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:border-[var(--border)] disabled:hover:text-[var(--text-muted)]"
            >
              新增命令
            </button>
          </div>
        </div>

        <div className="border-t border-[var(--border)] pt-6 text-xs leading-5 text-[var(--text-muted)]">
          <div className="mb-2 text-sm font-medium text-[var(--text)]">示例</div>
          <div className="space-y-1">
            <div>
              <code>g c</code> → <code>{'git add . && git commit -m "${1:-feat}"'}</code>
            </div>
            <div>
              <code>g p</code> →{' '}
              <code>{'git add . && git commit -m "${1:-feat}" && git push'}</code>
            </div>
            <div>
              <code>g m</code> →{' '}
              <code>{'git fetch origin "$1" && git merge --no-edit FETCH_HEAD'}</code>
            </div>
          </div>
        </div>
      </div>

      {importState && (
        <CommandImportDialog
          state={importState}
          localCommands={commands}
          pending={ioPending}
          onStrategyChange={changeImportStrategy}
          onConfirm={() => void applyImport()}
          onAcknowledgeShadowing={acknowledgeShadowing}
          onClose={closeImport}
        />
      )}
    </div>
  );
}

/** 导出文件默认名：quick-commands-YYYYMMDD.json */
function defaultCommandsFileName(): string {
  const now = new Date();
  const pad = (value: number) => String(value).padStart(2, '0');
  return `quick-commands-${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}.json`;
}

/** 导入策略选项与说明 */
const IMPORT_STRATEGIES: { value: ImportStrategy; label: string; hint: string }[] = [
  {
    value: 'keepLocal',
    label: '合并，冲突保留本地',
    hint: '默认。只追加本地没有的命令，同名命令保持不动。',
  },
  {
    value: 'overwrite',
    label: '合并，冲突用导入内容覆盖',
    hint: '同名命令以文件为准，其余追加。',
  },
  {
    value: 'replaceAll',
    label: '替换全部',
    hint: '清空当前命令，完全使用文件内容。',
  },
];

/** 预览行状态文案随策略变化 */
function importStatusLabel(status: ImportRowStatus, strategy: ImportStrategy): string {
  if (status === 'new') return '新增';
  if (status === 'identical') return '无变化';
  if (strategy === 'overwrite') return '覆盖';
  if (strategy === 'replaceAll') return '替换';
  return '保留本地';
}

function importStatusClass(status: ImportRowStatus, strategy: ImportStrategy): string {
  if (status === 'new') return 'text-[var(--accent)]';
  if (status === 'identical') return 'text-[var(--text-muted)]';
  if (strategy === 'overwrite' || strategy === 'replaceAll') return 'text-[var(--danger)]';
  return 'text-[var(--text)]';
}

/**
 * 导入预览弹层。
 *
 * 有 `issues` 时整份不可导入，只展示问题清单；否则展示策略、逐条状态与
 * 合并后总数。入口会覆盖系统命令时必须勾选确认，避免导入他人文件时静默劫持。
 */
function CommandImportDialog({
  state,
  localCommands,
  pending,
  onStrategyChange,
  onConfirm,
  onAcknowledgeShadowing,
  onClose,
}: {
  state: ImportDialogState;
  localCommands: CustomCommand[];
  pending: boolean;
  onStrategyChange: (strategy: ImportStrategy) => void;
  onConfirm: () => void;
  onAcknowledgeShadowing: (acknowledged: boolean) => void;
  onClose: () => void;
}) {
  const merged: ImportMergeResult = mergeImportedCommands(
    localCommands,
    state.document.commands,
    state.strategy,
  );
  const issues = state.document.issues;
  const hasIssues = issues.length > 0;
  const empty = state.document.commands.length === 0;
  const shadowed = state.document.shadowed ?? [];
  const listIssue = hasIssues ? null : validateCustomCommandList(merged.commands);
  const shadowingBlocked = shadowed.length > 0 && !state.acknowledged;
  const canConfirm = !hasIssues && !empty && !listIssue && !shadowingBlocked && !pending;

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.isComposing) return;
      event.preventDefault();
      if (!pending) onClose();
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [pending, onClose]);

  const summary = empty
    ? '文件里没有命令，无需导入。'
    : state.strategy === 'replaceAll'
      ? `将用文件中的 ${merged.total} 条命令替换当前的全部 ${localCommands.length} 条。`
      : `新增 ${merged.added} 条，${
          state.strategy === 'overwrite'
            ? `覆盖 ${merged.replaced} 条`
            : `保留本地 ${merged.kept} 条`
        }，无变化 ${merged.identical} 条，合并后共 ${merged.total} 条。`;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-6"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !pending) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="command-import-title"
        className="flex max-h-[80vh] w-full max-w-[560px] flex-col rounded-sm border border-[var(--border)] bg-[var(--bg)] shadow-2xl"
      >
        <div className="border-b border-[var(--border)] px-5 py-4">
          <h3
            id="command-import-title"
            className="text-base text-[var(--text)]"
            style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
          >
            导入终端命令
          </h3>
          <p className="mt-1 text-xs leading-5 text-[var(--text-muted)]">
            命令会在终端执行任意 shell 代码，只导入你信任的文件。文件为明文 JSON。
          </p>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
          {hasIssues ? (
            <div>
              <div className="text-sm text-[var(--danger)]">
                文件中有 {issues.length} 处问题，整份文件不会被导入。修好后重新选择文件。
              </div>
              <ul className="mt-2 space-y-1 text-xs text-[var(--danger)]">
                {issues.map((issue, index) => (
                  <li key={`${index}-${issue}`} className="break-all">
                    {issue}
                  </li>
                ))}
              </ul>
            </div>
          ) : (
            <div className="space-y-4">
              <div className="text-sm text-[var(--text)]">{summary}</div>

              <div className="space-y-2">
                {IMPORT_STRATEGIES.map(({ value, label, hint }) => (
                  <label
                    key={value}
                    className="flex cursor-pointer items-start gap-2 rounded-sm border border-[var(--border)] px-3 py-2 hover:bg-[var(--surface-active)]"
                  >
                    <input
                      type="radio"
                      name="command-import-strategy"
                      aria-label={label}
                      checked={state.strategy === value}
                      disabled={pending}
                      onChange={() => onStrategyChange(value)}
                      className="mt-0.5"
                    />
                    <span className="min-w-0">
                      <span className="block text-sm text-[var(--text)]">{label}</span>
                      <span className="block text-xs text-[var(--text-muted)]">{hint}</span>
                    </span>
                  </label>
                ))}
              </div>

              {shadowed.length > 0 && (
                <div className="rounded-sm border border-[var(--danger)] px-3 py-2">
                  <div className="text-xs font-medium text-[var(--danger)]">
                    以下入口会覆盖系统中的同名命令（Quick 的 bin 目录在 PATH 最前）：
                  </div>
                  <ul className="mt-1 space-y-0.5 text-[11px] text-[var(--text-muted)]">
                    {shadowed.map((entry) => (
                      <li key={entry.token} className="break-all">
                        <code>{entry.token}</code> → {entry.path}
                      </li>
                    ))}
                  </ul>
                  <label className="mt-2 flex items-start gap-2 text-xs text-[var(--text)]">
                    <input
                      type="checkbox"
                      checked={state.acknowledged}
                      disabled={pending}
                      onChange={(event) => onAcknowledgeShadowing(event.target.checked)}
                      className="mt-0.5"
                    />
                    <span>我知道这些入口会优先于系统命令</span>
                  </label>
                </div>
              )}

              {!empty && (
                <div className="space-y-1.5">
                  {merged.rows.map((row, index) => (
                    <div
                      key={`${index}-${row.command.name}`}
                      className="rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-2"
                    >
                      <div className="flex items-start justify-between gap-3">
                        <span
                          className="break-all text-sm text-[var(--text)]"
                          style={COMMAND_MONO_STYLE}
                        >
                          {row.command.name}
                        </span>
                        <span
                          className={`flex-none text-[11px] ${importStatusClass(
                            row.status,
                            state.strategy,
                          )}`}
                        >
                          {importStatusLabel(row.status, state.strategy)}
                        </span>
                      </div>
                      <div className="mt-1 whitespace-pre-wrap break-all text-xs text-[var(--text-muted)]">
                        {row.command.template}
                      </div>
                    </div>
                  ))}
                </div>
              )}

              {listIssue && <div className="text-xs text-[var(--danger)]">{listIssue}</div>}
            </div>
          )}

          {state.error && <div className="mt-3 text-xs text-[var(--danger)]">{state.error}</div>}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-[var(--border)] px-5 py-3">
          <button
            onClick={onClose}
            disabled={pending}
            className="rounded px-2 py-1 text-xs text-[var(--text-muted)] hover:text-[var(--text)] disabled:opacity-50"
          >
            {hasIssues ? '关闭' : '取消'}
          </button>
          {!hasIssues && (
            <button
              onClick={onConfirm}
              disabled={!canConfirm}
              className="rounded-sm bg-[var(--accent)] px-3 py-1 text-xs text-white disabled:opacity-50"
            >
              {pending ? '导入中…' : '确认导入'}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

/** 命令行的行内编辑器：编辑已有行与新增行共用 */
function CommandEditor({
  value,
  error,
  autoFocus,
  pending,
  onChange,
  onSave,
  onCancel,
}: {
  value: CustomCommand;
  error: string | null;
  autoFocus: boolean;
  pending: boolean;
  onChange: (next: CustomCommand) => void;
  onSave: () => void;
  onCancel: () => void;
}) {
  const canSave = Boolean(value.name.trim() && value.template.trim()) && !pending;
  const templateRef = useRef<HTMLTextAreaElement | null>(null);

  // 执行内容变长时向下增高；到上限后改为框内滚动，避免长模板只能看到两行
  useLayoutEffect(() => {
    const element = templateRef.current;
    if (!element) return;
    element.style.height = 'auto';
    element.style.height = `${Math.min(element.scrollHeight, COMMAND_TEMPLATE_MAX_HEIGHT)}px`;
  }, [value.template]);

  // Esc 用窗口级捕获监听，而不是依赖事件冒泡到容器：
  // 只要编辑器还开着，焦点在页面任何位置都能取消，避免提示可见却按不动的观感。
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.isComposing) return;
      event.preventDefault();
      if (!pending) onCancel();
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [pending, onCancel]);

  return (
    <div
      className="space-y-2 rounded-sm border border-[var(--accent)] bg-[var(--surface)] px-2.5 py-2"
      onKeyDown={(event) => {
        if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
          event.preventDefault();
          if (canSave) onSave();
        }
      }}
    >
      <input
        type="text"
        aria-label="命令名称"
        value={value.name}
        onChange={(event) => onChange({ ...value, name: event.target.value })}
        placeholder="名称，如 g c"
        maxLength={MAX_COMMAND_NAME_LENGTH}
        autoFocus={autoFocus}
        disabled={pending}
        className={COMMAND_INPUT_CLASS}
      />
      <textarea
        ref={templateRef}
        aria-label="执行内容"
        value={value.template}
        onChange={(event) => onChange({ ...value, template: event.target.value })}
        placeholder={'执行内容，如 git add . && git commit -m "${1:-feat}"'}
        rows={2}
        maxLength={MAX_COMMAND_TEMPLATE_BYTES}
        disabled={pending}
        className={`${COMMAND_INPUT_CLASS} min-h-[2.75rem] max-h-[320px] resize-none overflow-y-auto text-xs`}
        style={COMMAND_MONO_STYLE}
      />
      {error && <div className="text-xs text-[var(--danger)]">{error}</div>}
      <div className="flex items-center gap-2">
        <button
          onClick={onSave}
          disabled={!canSave}
          className="rounded-sm bg-[var(--accent)] px-2.5 py-1 text-xs text-white disabled:opacity-50"
        >
          {pending ? '保存中…' : '保存'}
        </button>
        <button
          onClick={onCancel}
          disabled={pending}
          className="rounded px-2 py-1 text-xs text-[var(--text-muted)] hover:text-[var(--text)] disabled:opacity-50"
        >
          取消
        </button>
        <span className="ml-auto text-[11px] text-[var(--text-muted)]">
          Esc 取消 · Ctrl+Enter 保存
        </span>
      </div>
    </div>
  );
}

/** 应用搜索条数输入（3-10） */
function LauncherAppLimitInput({
  settings,
  onUpdate,
}: {
  settings: Settings;
  onUpdate: <K extends keyof Settings>(key: K, value: Settings[K]) => void;
}) {
  const [draft, setDraft] = useState(String(settings.launcher_app_limit));
  const [error, setError] = useState<string | null>(null);

  const commit = async () => {
    const value = Number(draft);
    if (value === settings.launcher_app_limit) return;
    if (isNaN(value) || value < 3 || value > 10) {
      setError('请输入 3-10 之间的数字');
      return;
    }
    try {
      await onUpdate('launcher_app_limit', value);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div>
      <input
        type="number"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === 'Enter') commit();
        }}
        min={3}
        max={10}
        className="w-20 rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-sm text-[var(--text)] focus:border-[var(--accent)] focus:outline-none"
      />
      {error && <div className="mt-1 text-xs text-[var(--danger)]">{error}</div>}
    </div>
  );
}

/** 搜索引擎列表（增删改排序） */
function SearchEngineList({
  engines,
  onChange,
}: {
  engines: import('../lib/clipboard').SearchEngine[];
  onChange: (engines: import('../lib/clipboard').SearchEngine[]) => void;
}) {
  const [newName, setNewName] = useState('');
  const [newUrl, setNewUrl] = useState('');
  const [error, setError] = useState<string | null>(null);

  const addEngine = () => {
    const name = newName.trim();
    const urlTemplate = newUrl.trim();

    if (!name) {
      setError('请输入搜索引擎名称');
      return;
    }
    if (name.length > 20) {
      setError('名称不能超过 20 个字符');
      return;
    }
    if (!urlTemplate) {
      setError('请输入 URL 模板');
      return;
    }
    if (!urlTemplate.includes('{query}')) {
      setError('URL 模板必须包含 {query} 占位符');
      return;
    }
    if (!urlTemplate.startsWith('https://')) {
      setError('URL 必须以 https:// 开头');
      return;
    }

    onChange([...engines, { name, url_template: urlTemplate }]);
    setNewName('');
    setNewUrl('');
    setError(null);
  };

  const removeEngine = (index: number) => {
    onChange(engines.filter((_, i) => i !== index));
  };

  const moveUp = (index: number) => {
    if (index === 0) return;
    const newEngines = [...engines];
    const item = newEngines.splice(index, 1)[0];
    if (item) {
      newEngines.splice(index - 1, 0, item);
      onChange(newEngines);
    }
  };

  const moveDown = (index: number) => {
    if (index === engines.length - 1) return;
    const newEngines = [...engines];
    const item = newEngines.splice(index, 1)[0];
    if (item) {
      newEngines.splice(index + 1, 0, item);
      onChange(newEngines);
    }
  };

  return (
    <div className="space-y-3">
      {/* 搜索引擎列表 */}
      <div className="space-y-2">
        {engines.map((engine, index) => (
          <div
            key={index}
            className="flex items-center justify-between rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-2"
          >
            <div className="flex items-center gap-2">
              <SearchEngineIcon name={engine.name} />
              <span className="text-sm text-[var(--text)]">{engine.name}</span>
            </div>
            <div className="flex items-center gap-1">
              <button
                onClick={() => moveUp(index)}
                disabled={index === 0}
                className="rounded px-1.5 py-0.5 text-xs text-[var(--text-muted)] hover:bg-[var(--surface-active)] disabled:opacity-30"
                title="上移"
              >
                ↑
              </button>
              <button
                onClick={() => moveDown(index)}
                disabled={index === engines.length - 1}
                className="rounded px-1.5 py-0.5 text-xs text-[var(--text-muted)] hover:bg-[var(--surface-active)] disabled:opacity-30"
                title="下移"
              >
                ↓
              </button>
              <button
                onClick={() => removeEngine(index)}
                className="rounded px-1.5 py-0.5 text-xs text-[var(--text-muted)] hover:text-[var(--danger)]"
                title="删除"
              >
                ✕
              </button>
            </div>
          </div>
        ))}
      </div>

      {/* 添加新搜索引擎 */}
      {engines.length < 3 && (
        <div className="space-y-2 border-t border-[var(--border)] pt-3">
          <input
            type="text"
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
            placeholder="名称（如 Google）"
            maxLength={20}
            className="w-full rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-sm text-[var(--text)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)] focus:outline-none"
          />
          <input
            type="text"
            value={newUrl}
            onChange={(e) => setNewUrl(e.target.value)}
            placeholder="URL 模板（含 {query}，如 https://www.google.com/search?q={query}）"
            className="w-full rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-sm text-[var(--text)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)] focus:outline-none"
          />
          {error && <div className="text-xs text-[var(--danger)]">{error}</div>}
          <button
            onClick={addEngine}
            disabled={!newName.trim() || !newUrl.trim()}
            className="rounded-sm bg-[var(--accent)] px-3 py-1.5 text-sm text-white disabled:opacity-50"
          >
            添加搜索引擎
          </button>
        </div>
      )}
    </div>
  );
}

/** 搜索引擎图标（品牌 logo 或首字占位） */
function SearchEngineIcon({ name }: { name: string }) {
  const lowerName = name.toLowerCase();

  if (lowerName === 'google') {
    return (
      <svg className="h-5 w-5" viewBox="0 0 24 24" aria-hidden="true">
        <path
          fill="#4285F4"
          d="M22.56 12.25c0-.78-.07-1.53-.2-2.25H12v4.26h5.92c-.26 1.37-1.04 2.53-2.21 3.31v2.77h3.57c2.08-1.92 3.28-4.74 3.28-8.09z"
        />
        <path
          fill="#34A853"
          d="M12 23c2.97 0 5.46-.98 7.28-2.66l-3.57-2.77c-.98.66-2.23 1.06-3.71 1.06-2.86 0-5.29-1.93-6.16-4.53H2.18v2.84C3.99 20.53 7.7 23 12 23z"
        />
        <path
          fill="#FBBC05"
          d="M5.84 14.09c-.22-.66-.35-1.36-.35-2.09s.13-1.43.35-2.09V7.07H2.18C1.43 8.55 1 10.22 1 12s.43 3.45 1.18 4.93l2.85-2.22.81-.62z"
        />
        <path
          fill="#EA4335"
          d="M12 5.38c1.62 0 3.06.56 4.21 1.64l3.15-3.15C17.45 2.09 14.97 1 12 1 7.7 1 3.99 3.47 2.18 7.07l3.66 2.84c.87-2.6 3.3-4.53 6.16-4.53z"
        />
      </svg>
    );
  }

  if (lowerName === '百度' || lowerName === 'baidu') {
    return (
      <svg className="h-5 w-5" viewBox="0 0 24 24" aria-hidden="true">
        <rect width="24" height="24" rx="4" fill="#2932E1" />
        <text
          x="12"
          y="17"
          textAnchor="middle"
          fill="white"
          fontSize="14"
          fontWeight="bold"
          fontFamily="'Microsoft YaHei', sans-serif"
        >
          百
        </text>
      </svg>
    );
  }

  // 自定义引擎：首字占位
  const firstChar = name.charAt(0).toUpperCase();
  return (
    <span className="flex h-5 w-5 items-center justify-center rounded bg-[var(--accent)] text-xs font-medium text-white">
      {firstChar}
    </span>
  );
}

function HotkeysTab({
  settings,
  onUpdate,
}: {
  settings: Settings;
  onUpdate: <K extends keyof Settings>(key: K, value: Settings[K]) => void;
}) {
  const handleLauncherSave = async (value: string) => {
    await onUpdate('launcher_hotkey', value);
  };

  const handleClipboardSave = async (value: string) => {
    await onUpdate('clipboard_hotkey', value);
  };

  const handleConvertSave = async (value: string) => {
    await onUpdate('convert_hotkey', value);
  };

  const handleScreenshotSave = async (value: string) => {
    await onUpdate('screenshot_hotkey', value);
  };

  return (
    <div className="max-w-[560px]">
      <h2
        className="mb-8 text-base text-[var(--text)]"
        style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
      >
        热键设置
      </h2>
      
      <div className="space-y-8">
        {/* 启动器热键 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">启动器</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              打开应用启动器
            </div>
            <HotkeyAvailability accelerator={settings.launcher_hotkey} />
          </div>
          <HotkeyRecorder
            value={settings.launcher_hotkey}
            action="launcher"
            onSave={handleLauncherSave}
            placeholder="点击录制"
          />
        </div>

        {/* 剪贴板热键 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">剪贴板历史</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              打开剪贴板历史面板
            </div>
            <HotkeyAvailability accelerator={settings.clipboard_hotkey} />
          </div>
          <HotkeyRecorder
            value={settings.clipboard_hotkey}
            action="clipboard"
            onSave={handleClipboardSave}
            placeholder="点击录制"
          />
        </div>

        {/* 转换热键 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">快速转换</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              打开快速转换面板
            </div>
            <HotkeyAvailability accelerator={settings.convert_hotkey} />
          </div>
          <HotkeyRecorder
            value={settings.convert_hotkey}
            action="convert"
            onSave={handleConvertSave}
            placeholder="点击录制"
          />
        </div>

        {/* 截图热键 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">截图</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              截取屏幕区域并标注
            </div>
            <HotkeyAvailability accelerator={settings.screenshot_hotkey} />
          </div>
          <HotkeyRecorder
            value={settings.screenshot_hotkey}
            action="screenshot"
            onSave={handleScreenshotSave}
            placeholder="点击录制"
          />
        </div>

        {/* 提示 */}
        <div className="border-t border-[var(--border)] pt-6">
          <p className="text-xs text-[var(--text-muted)] leading-relaxed">
            点击按钮后按下组合键即可录制。按 Esc 取消，按 Backspace 清空。
          </p>
          <p className="mt-2 text-xs text-[var(--text-muted)] leading-relaxed">
            含 Win 键的组合（如 Win+空格）也可以录制：按住 Win 再按主键即可。
          </p>
        </div>
      </div>
    </div>
  );
}

/**
 * 热键可用性实测结果
 *
 * 进入热键页时自动探测一次；点击「重新检测」可再次探测。
 * 探测的是「该组合键此刻能否被注册」，用来区分：
 * - 当前可用
 * - 已被系统或其他程序占用（如桌面环境的 Win+空格）
 * - 格式无效
 */
function HotkeyAvailability({ accelerator }: { accelerator: string }) {
  const [result, setResult] = useState<HotkeyProbeResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);

  const check = useCallback(async () => {
    setChecking(true);
    setError(null);
    try {
      const r = await ipc.hotkeyProbe(accelerator);
      setResult(r);
    } catch (err) {
      // 探测环境故障：后端直接报错，这里展示可操作的中文提示
      setResult(null);
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setChecking(false);
    }
  }, [accelerator]);

  // 进入页面自动探测一次；accelerator 变化时重新探测。
  // useEffect 依赖 [check]，check 依赖 [accelerator]，因此 accelerator 变化才触发，
  // 不会形成循环（check 内部只 setState，不改 accelerator）。
  useEffect(() => {
    if (!accelerator) return;
    void check();
  }, [check, accelerator]);

  if (!accelerator) {
    return null;
  }

  const tone = error
    ? 'text-red-500'
    : result?.reason === 'available'
      ? 'text-green-600'
      : 'text-red-500';

  return (
    <div className="mt-1 flex items-center gap-2 text-xs">
      {checking ? (
        <span className="text-[var(--text-muted)]">检测中...</span>
      ) : (
        <span className={tone}>{error ?? result?.message ?? '无法检测'}</span>
      )}
      <button
        type="button"
        onClick={() => void check()}
        className="text-[var(--text-muted)] underline hover:text-[var(--text)]"
      >
        重新检测
      </button>
    </div>
  );
}

function ClipboardTab({
  settings,
  onUpdate,
}: {
  settings: Settings;
  onUpdate: <K extends keyof Settings>(key: K, value: Settings[K]) => void;
}) {
  return (
    <div className="max-w-[560px]">
      <h2
        className="mb-8 text-base text-[var(--text)]"
        style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
      >
        剪贴板设置
      </h2>
      
      <div className="space-y-8">
        {/* 记录文本 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">记录文本</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              保存复制的文本内容（含富文本）
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.record_text}
              onChange={(e) => onUpdate('record_text', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* 记录图片 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">记录图片</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              保存复制的图片
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.record_image}
              onChange={(e) => onUpdate('record_image', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* 记录文件列表 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">记录文件列表</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              保存复制的文件路径列表
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.record_files}
              onChange={(e) => onUpdate('record_files', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* 保留天数 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">保留天数</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              自动清理超过指定天数的记录
            </div>
          </div>
          <select
            value={settings.retention_days}
            onChange={(e) => onUpdate('retention_days', Number(e.target.value))}
            className="rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-sm text-[var(--text)] focus:border-[var(--accent)] focus:outline-none"
          >
            <option value={7}>7 天</option>
            <option value={15}>15 天</option>
            <option value={30}>30 天</option>
            <option value={90}>90 天</option>
            <option value={-1}>永不</option>
          </select>
        </div>

        {/* 条数上限 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">条数上限</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              最多保存的记录数量（1000-50000）
            </div>
          </div>
          <MaxItemsInput settings={settings} onUpdate={onUpdate} />
        </div>

        {/* blob 预算 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">图片存储预算</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              图片占用的磁盘空间上限（100-2000 MB）
            </div>
          </div>
          <select
            value={settings.blob_budget_mb}
            onChange={(e) => onUpdate('blob_budget_mb', Number(e.target.value))}
            className="rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-sm text-[var(--text)] focus:border-[var(--accent)] focus:outline-none"
          >
            {[100, 200, 500, 1000, 2000].map((mb) => (
              <option key={mb} value={mb}>
                {mb} MB
              </option>
            ))}
          </select>
        </div>

        {/* 粘贴后还原 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">粘贴后还原原剪贴板</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              粘贴后恢复剪贴板到粘贴前的内容
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.restore_clipboard_after_paste}
              onChange={(e) => onUpdate('restore_clipboard_after_paste', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>
      </div>
    </div>
  );
}

function MaxItemsInput({
  settings,
  onUpdate,
}: {
  settings: Settings;
  onUpdate: <K extends keyof Settings>(key: K, value: Settings[K]) => void;
}) {
  const [draft, setDraft] = useState(String(settings.max_items));
  const [error, setError] = useState<string | null>(null);

  const commit = async () => {
    const value = Number(draft);
    if (value === settings.max_items) return;
    if (isNaN(value) || value < 1000 || value > 50000) {
      setError('请输入 1000-50000 之间的数字');
      return;
    }
    try {
      await onUpdate('max_items', value);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div>
      <input
        type="number"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === 'Enter') commit();
        }}
        min={1000}
        max={50000}
        className="w-24 rounded-sm border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-sm text-[var(--text)] focus:border-[var(--accent)] focus:outline-none"
      />
      {error && <div className="mt-1 text-xs text-[var(--danger)]">{error}</div>}
    </div>
  );
}

function PrivacyTab() {
  const [confirmClear, setConfirmClear] = useState(false);

  const handleClearHistory = async () => {
    if (!confirmClear) {
      setConfirmClear(true);
      return;
    }
    
    try {
      await ipc.clipboardClear(true); // include_pinned
      setConfirmClear(false);
    } catch (err) {
      console.error('清空历史失败:', err);
    }
  };

  return (
    <div className="max-w-[560px]">
      <h2
        className="mb-8 text-base text-[var(--text)]"
        style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
      >
        隐私设置
      </h2>
      
      <div className="space-y-8">
        {/* 清空历史 */}
        <div className="border-b border-[var(--border)] pb-8">
          <div className="mb-3 text-sm font-medium text-[var(--text)]">清空历史记录</div>
          <div className="mb-4 text-xs text-[var(--text-muted)]">
            删除所有剪贴板历史记录（包括置顶项）
          </div>
          <button
            onClick={handleClearHistory}
            className="text-sm text-[var(--danger)] underline underline-offset-4 hover:opacity-80"
          >
            {confirmClear ? '确认清空' : '清空历史'}
          </button>
          {confirmClear && (
            <button
              onClick={() => setConfirmClear(false)}
              className="ml-4 text-sm text-[var(--text-muted)] hover:text-[var(--text)]"
            >
              取消
            </button>
          )}
        </div>

        <p className="text-xs text-[var(--text-muted)] leading-relaxed">
          剪贴板数据仅本地存储，不会上传到云端。
        </p>
      </div>
    </div>
  );
}

function AboutTab() {
  const [dataDir, setDataDir] = useState<string | null>(null);
  const [dirError, setDirError] = useState<string | null>(null);

  useEffect(() => {
    ipc
      .appDataDir()
      .then(setDataDir)
      .catch((err) => setDirError(err instanceof Error ? err.message : String(err)));
  }, []);

  const openDataDir = async () => {
    setDirError(null);
    try {
      await ipc.appDataDirOpen();
    } catch (err) {
      setDirError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div className="max-w-[560px]">
      <h2
        className="mb-8 text-base text-[var(--text)]"
        style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
      >
        关于
      </h2>
      
      <div className="space-y-6">
        <div className="border-b border-[var(--border)] pb-6">
          <div
            className="mb-2 text-lg text-[var(--text)]"
            style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.1em' }}
          >
            _quick_
          </div>
          <div className="text-xs text-[var(--text-muted)]">版本 0.1.0</div>
        </div>

        <div>
          <div className="mb-2 text-sm font-medium text-[var(--text)]">数据目录</div>
          <div
            className="break-all text-xs text-[var(--text-muted)]"
            style={{ fontFamily: "'JetBrains Mono', 'Cascadia Mono', Consolas, monospace" }}
          >
            {dataDir ?? '读取中…'}
          </div>
          {dirError && <div className="mt-1 text-xs text-[var(--danger)]">{dirError}</div>}
          <button
            onClick={openDataDir}
            className="mt-3 text-sm text-[var(--accent)] underline underline-offset-4 hover:opacity-80"
          >
            打开目录
          </button>
        </div>

        <div>
          <div className="mb-2 text-sm font-medium text-[var(--text)]">技术栈</div>
          <div
            className="text-xs text-[var(--text-muted)]"
            style={{ fontFamily: "'JetBrains Mono', 'Cascadia Mono', Consolas, monospace" }}
          >
            Tauri 2 + Rust + React 19 + TypeScript
          </div>
        </div>

        <p className="border-t border-[var(--border)] pt-6 text-xs text-[var(--text-muted)] leading-relaxed">
          Quick 是一个跨平台常驻效率工具，提供启动器和剪贴板历史功能。
        </p>
      </div>
    </div>
  );
}

function ConvertTab({
  settings,
  onUpdate,
}: {
  settings: Settings;
  onUpdate: <K extends keyof Settings>(key: K, value: Settings[K]) => void;
}) {
  return (
    <div className="max-w-[560px]">
      <h2
        className="mb-8 text-base text-[var(--text)]"
        style={{ fontFamily: "'LXGW WenKai', 'Noto Serif SC', serif", letterSpacing: '0.05em' }}
      >
        转换设置
      </h2>

      <div className="space-y-8">
        {/* MD5 转换 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">MD5 转换</div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.convert_md5_enabled}
              onChange={(e) => onUpdate('convert_md5_enabled', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* JSON 格式化 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">JSON 格式化</div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.convert_json_enabled}
              onChange={(e) => onUpdate('convert_json_enabled', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* JSON 详情窗口失焦行为 */}
        <div className="flex items-start justify-between gap-6">
          <div className="flex-1">
            <div className="text-sm font-medium text-[var(--text)]">JSON 详情窗口失焦时自动关闭</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">
              关闭后，点击外部区域时 JSON 详情窗口不会自动隐藏
            </div>
          </div>
          <label className="relative inline-flex cursor-pointer items-center">
            <input
              type="checkbox"
              checked={settings.json_detail_close_on_blur}
              onChange={(e) => onUpdate('json_detail_close_on_blur', e.target.checked)}
              className="peer sr-only"
            />
            <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
          </label>
        </div>

        {/* 时间和时间戳互转（包含时区列表） */}
        <div className="border-t border-[var(--border)] pt-8">
          <div className="flex items-start justify-between gap-6 mb-4">
            <div className="flex-1">
              <div className="text-sm font-medium text-[var(--text)]">时间和时间戳互转</div>
            </div>
            <label className="relative inline-flex cursor-pointer items-center">
              <input
                type="checkbox"
                checked={settings.convert_time_enabled}
                onChange={(e) => onUpdate('convert_time_enabled', e.target.checked)}
                className="peer sr-only"
              />
              <div className="peer h-6 w-11 rounded-full bg-[var(--surface-active)] after:absolute after:left-[2px] after:top-[2px] after:h-5 after:w-5 after:rounded-full after:border after:border-[var(--border)] after:bg-white after:transition-all after:content-[''] peer-checked:bg-[var(--accent)] peer-checked:after:translate-x-full peer-checked:after:border-white"></div>
            </label>
          </div>

          {/* 时区列表（独立组件，避免整页重绘） */}
          <MemoizedTimezoneSection
            enabled={settings.convert_time_enabled}
            timezones={settings.convert_timezones}
            onChange={(timezones) => onUpdate('convert_timezones', timezones)}
          />
        </div>
      </div>
    </div>
  );
}

function TimezoneSection({
  enabled,
  timezones,
  onChange,
}: {
  enabled: boolean;
  timezones: string[];
  onChange: (timezones: string[]) => void;
}) {
  return (
    <div style={{ display: enabled ? 'block' : 'none' }}>
      <div className="mb-3 flex items-center justify-between">
        <div className="text-xs font-medium text-[var(--text-muted)]">时区列表</div>
        <div className="text-xs text-[var(--text-muted)]">转换后按顺序排列</div>
      </div>
      <TimezoneList timezones={timezones} onChange={onChange} />
    </div>
  );
}

const MemoizedTimezoneSection = memo(TimezoneSection);

function TimezoneList({
  timezones,
  onChange,
}: {
  timezones: string[];
  onChange: (timezones: string[]) => void;
}) {
  const [newTz, setNewTz] = useState('');

  const PRESETS = [
    { label: 'UTC -12', value: '-12' },
    { label: 'UTC -11', value: '-11' },
    { label: 'UTC -10', value: '-10' },
    { label: 'UTC -9', value: '-9' },
    { label: 'UTC -8', value: '-8' },
    { label: 'UTC -7', value: '-7' },
    { label: 'UTC -6', value: '-6' },
    { label: 'UTC -5', value: '-5' },
    { label: 'UTC -4', value: '-4' },
    { label: 'UTC -3', value: '-3' },
    { label: 'UTC -2', value: '-2' },
    { label: 'UTC -1', value: '-1' },
    { label: 'UTC +0', value: '0' },
    { label: 'UTC +1', value: '+1' },
    { label: 'UTC +2', value: '+2' },
    { label: 'UTC +3', value: '+3' },
    { label: 'UTC +4', value: '+4' },
    { label: 'UTC +5', value: '+5' },
    { label: 'UTC +5:30', value: '+5:30' },
    { label: 'UTC +6', value: '+6' },
    { label: 'UTC +7', value: '+7' },
    { label: 'UTC +8', value: '+8' },
    { label: 'UTC +9', value: '+9' },
    { label: 'UTC +10', value: '+10' },
    { label: 'UTC +11', value: '+11' },
    { label: 'UTC +12', value: '+12' },
  ];

  const addTimezone = (value: string) => {
    if (!value || timezones.includes(value)) return;
    onChange([...timezones, value]);
  };

  const removeTimezone = (index: number) => {
    if (timezones.length <= 1) return;
    onChange(timezones.filter((_, i) => i !== index));
  };

  const moveUp = (index: number) => {
    if (index === 0) return;
    const newTimezones = [...timezones];
    const item = newTimezones.splice(index, 1)[0];
    if (item) {
      newTimezones.splice(index - 1, 0, item);
      onChange(newTimezones);
    }
  };

  const moveDown = (index: number) => {
    if (index === timezones.length - 1) return;
    const newTimezones = [...timezones];
    const item = newTimezones.splice(index, 1)[0];
    if (item) {
      newTimezones.splice(index + 1, 0, item);
      onChange(newTimezones);
    }
  };

  const handleAddCustom = () => {
    if (newTz.trim()) {
      addTimezone(newTz.trim());
      setNewTz('');
    }
  };

  return (
    <div className="space-y-2">
      {/* 预设时区下拉 */}
      <div className="flex gap-2">
        <select
          value=""
          onChange={(e) => {
            if (e.target.value) {
              addTimezone(e.target.value);
              e.target.value = '';
            }
          }}
          className="flex-1 rounded-sm border border-[var(--border)] bg-[var(--surface)] px-2 py-1 text-xs text-[var(--text)] focus:border-[var(--accent)] focus:outline-none"
        >
          <option value="">选择预设时区…</option>
          {PRESETS.map((preset) => (
            <option key={preset.value} value={preset.value} disabled={timezones.includes(preset.value)}>
              {preset.label}
            </option>
          ))}
        </select>
      </div>

      {/* 自定义时区输入 */}
      <div className="flex gap-2">
        <input
          type="text"
          value={newTz}
          onChange={(e) => setNewTz(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') handleAddCustom();
          }}
          placeholder="自定义（如 +5:45）"
          className="flex-1 rounded-sm border border-[var(--border)] bg-[var(--surface)] px-2 py-1 text-xs text-[var(--text)] placeholder:text-[var(--text-muted)] focus:border-[var(--accent)] focus:outline-none"
        />
        <button
          onClick={handleAddCustom}
          disabled={!newTz.trim()}
          className="rounded-sm bg-[var(--accent)] px-3 py-1 text-xs text-white disabled:opacity-50"
        >
          添加
        </button>
      </div>

      {/* 时区列表（可上下移动排序） */}
      <div className="space-y-1">
        {timezones.map((tz, index) => (
          <div
            key={tz}
            className="flex items-center justify-between rounded-sm border border-[var(--border)] bg-[var(--surface)] px-2 py-1.5"
          >
            <div className="flex items-center gap-2">
              <span className="text-xs text-[var(--text)]">
                UTC {tz.startsWith('+') || tz.startsWith('-') ? tz : `+${tz}`}
              </span>
            </div>
            <div className="flex items-center gap-1">
              <button
                onClick={() => moveUp(index)}
                disabled={index === 0}
                className="rounded px-1.5 py-0.5 text-xs text-[var(--text-muted)] hover:bg-[var(--surface-active)] disabled:opacity-30"
                title="上移"
              >
                ↑
              </button>
              <button
                onClick={() => moveDown(index)}
                disabled={index === timezones.length - 1}
                className="rounded px-1.5 py-0.5 text-xs text-[var(--text-muted)] hover:bg-[var(--surface-active)] disabled:opacity-30"
                title="下移"
              >
                ↓
              </button>
              <button
                onClick={() => removeTimezone(index)}
                disabled={timezones.length <= 1}
                className="rounded px-1.5 py-0.5 text-xs text-[var(--text-muted)] hover:text-[var(--danger)] disabled:opacity-30"
                title="删除"
              >
                ✕
              </button>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
