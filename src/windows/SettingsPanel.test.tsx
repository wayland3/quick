import { beforeEach, describe, expect, it, vi } from 'vitest';
import { listen } from '@tauri-apps/api/event';
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { SettingsPanel } from './SettingsPanel';
import { ipc } from '../lib/ipc';
import type { CommandsImportDocument } from '../lib/ipc';
import type { Settings } from '../lib/clipboard';

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(),
  save: vi.fn(),
}));

vi.mock('../lib/ipc', () => ({
  ipc: {
    settingsGet: vi.fn(),
    settingsUpdate: vi.fn(),
    hotkeyProbe: vi.fn(),
    hotkeySuspend: vi.fn(),
    hotkeyResume: vi.fn(),
    appDataDir: vi.fn(),
    appDataDirOpen: vi.fn(),
    commandsExport: vi.fn(),
    commandsImportRead: vi.fn(),
  },
}));

const settings: Settings = {
  launcher_hotkey: 'Super+Space',
  clipboard_hotkey: 'Alt+V',
  retention_days: 15,
  max_items: 10000,
  blob_budget_mb: 500,
  record_text: true,
  record_image: true,
  record_files: true,
  excluded_apps: [],
  theme: 'system',
  autostart: false,
  pause_recording: false,
  restore_clipboard_after_paste: false,
  convert_hotkey: 'Alt+Q',
  screenshot_hotkey: 'Alt+A',
  convert_time_enabled: true,
  convert_md5_enabled: true,
  convert_json_enabled: true,
  convert_timezones: ['+8', '0'],
  calc_enabled: true,
  translate_enabled: true,
  translate_web_enabled: true,
  search_enabled: true,
  launcher_app_limit: 5,
  search_engines: [
    { name: 'Google', url_template: 'https://www.google.com/search?q={query}' },
    { name: '百度', url_template: 'https://www.baidu.com/s?wd={query}' },
  ],
  selection_copy_fallback: true,
  json_detail_close_on_blur: true,
  custom_commands: [],
};

describe('设置窗口常规页', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipc.settingsGet).mockResolvedValue(settings);
  });

  it('底部展示划词读取说明', async () => {
    render(<SettingsPanel />);
    await waitFor(() => expect(screen.getByText('常规')).toBeDefined());

    expect(screen.getByText('划词读取说明')).toBeDefined();
    expect(screen.getByText(/VS Code：默认不向系统暴露编辑器选区/)).toBeDefined();
    expect(screen.getByText(/终端里的 TUI（如 opencode）/)).toBeDefined();
    expect(screen.getByText(/以上限制只影响划词预填/)).toBeDefined();
  });

  it('展示划词 Ctrl+C 回退开关并可切换', async () => {
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      selection_copy_fallback: false,
    });
    render(<SettingsPanel />);
    await waitFor(() => expect(screen.getByText('常规')).toBeDefined());

    const toggle = screen.getByRole('checkbox', {
      name: /划词读取增强/,
    }) as HTMLInputElement;
    expect(toggle.checked).toBe(true);

    await act(async () => {
      fireEvent.click(toggle);
    });
    expect(ipc.settingsUpdate).toHaveBeenCalledWith(
      expect.objectContaining({ selection_copy_fallback: false }),
    );
  });
});

describe('设置窗口启动器页', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipc.settingsGet).mockResolvedValue(settings);
  });

  it('计算器开关默认开启并可关闭', async () => {
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      calc_enabled: false,
    });
    render(<SettingsPanel />);
    await waitFor(() => expect(screen.getByText('常规')).toBeDefined());
    fireEvent.click(screen.getByText('启动器'));
    await waitFor(() => expect(screen.getByText('启动器设置')).toBeDefined());

    const toggle = screen.getByRole('checkbox', {
      name: /计算器/,
    }) as HTMLInputElement;
    expect(toggle.checked).toBe(true);

    await act(async () => {
      fireEvent.click(toggle);
    });
    expect(ipc.settingsUpdate).toHaveBeenCalledWith(
      expect.objectContaining({ calc_enabled: false }),
    );
  });

  it('在线翻译开关默认开启并可关闭', async () => {
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      translate_web_enabled: false,
    });
    render(<SettingsPanel />);
    await waitFor(() => expect(screen.getByText('常规')).toBeDefined());
    fireEvent.click(screen.getByText('启动器'));
    await waitFor(() => expect(screen.getByText('启动器设置')).toBeDefined());

    const toggle = screen.getByRole('checkbox', {
      name: '在线翻译',
    }) as HTMLInputElement;
    expect(toggle.checked).toBe(true);

    await act(async () => {
      fireEvent.click(toggle);
    });
    expect(ipc.settingsUpdate).toHaveBeenCalledWith(
      expect.objectContaining({ translate_web_enabled: false }),
    );
  });
});

describe('设置窗口命令页', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipc.settingsGet).mockResolvedValue(settings);
  });

  async function openCommandsTab() {
    render(<SettingsPanel />);
    await waitFor(() => expect(screen.getByText('常规')).toBeDefined());
    fireEvent.click(screen.getByText('命令'));
    await waitFor(() => expect(screen.getByText('终端命令')).toBeDefined());
  }

  it('初始只有列表和新增入口，不出现输入框', async () => {
    await openCommandsTab();

    expect(screen.queryByRole('textbox')).toBeNull();
    expect(screen.getByRole('button', { name: '新增命令' })).toBeDefined();
  });

  it('点新增命令后在列表末尾输入并保存', async () => {
    const added = {
      name: 'g c',
      template: 'git add . && git commit -m "${1:-feat}"',
    };
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      custom_commands: [added],
    });

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '新增命令' }));
    fireEvent.change(screen.getByLabelText('命令名称'), {
      target: { value: ' g  c ' },
    });
    fireEvent.change(screen.getByLabelText('执行内容'), {
      target: { value: 'git add . && git commit -m "${1:-feat}"' },
    });
    fireEvent.click(screen.getByRole('button', { name: '保存' }));

    await waitFor(() => {
      expect(ipc.settingsUpdate).toHaveBeenCalledWith({
        custom_commands: [added],
      });
    });
  });

  it('点编辑后在原行内修改并原位保存', async () => {
    const existing = [
      { name: 'g c', template: 'git add . && git commit -m "${1:-feat}"' },
      { name: 'g p', template: 'git push' },
    ];
    const edited = [
      { name: 'g c', template: 'git status' },
      existing[1]!,
    ];
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: existing,
    });
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      custom_commands: edited,
    });

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '编辑 g c' }));
    const templateInput = screen.getByLabelText('执行内容') as HTMLTextAreaElement;
    expect(templateInput.value).toBe('git add . && git commit -m "${1:-feat}"');

    fireEvent.change(templateInput, { target: { value: 'git status' } });
    fireEvent.click(screen.getByRole('button', { name: '保存' }));

    await waitFor(() => {
      expect(ipc.settingsUpdate).toHaveBeenCalledWith({
        custom_commands: edited,
      });
    });
  });

  it('执行内容随文本自动增高，到上限后改为框内滚动', async () => {
    await openCommandsTab();
    fireEvent.click(screen.getByRole('button', { name: '新增命令' }));
    const textarea = screen.getByLabelText('执行内容') as HTMLTextAreaElement;

    // jsdom 没有布局：直接给 scrollHeight 打桩，验证高度按内容设置
    Object.defineProperty(textarea, 'scrollHeight', {
      configurable: true,
      value: 120,
    });
    fireEvent.change(textarea, { target: { value: 'line1\nline2\nline3' } });
    expect(textarea.style.height).toBe('120px');

    Object.defineProperty(textarea, 'scrollHeight', {
      configurable: true,
      value: 999,
    });
    fireEvent.change(textarea, { target: { value: 'echo '.repeat(200) } });
    expect(textarea.style.height).toBe('320px');
    expect(textarea.className).toContain('overflow-y-auto');
    expect(textarea.className).toContain('resize-none');
  });

  it('取消编辑后回到展示态且不保存', async () => {
    const existing = [{ name: 'g c', template: 'git status' }];
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: existing,
    });

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '编辑 g c' }));
    fireEvent.change(screen.getByLabelText('执行内容'), {
      target: { value: 'git stash' },
    });
    fireEvent.click(screen.getByRole('button', { name: '取消' }));

    expect(screen.queryByLabelText('执行内容')).toBeNull();
    expect(screen.getByText('git status')).toBeDefined();
    expect(ipc.settingsUpdate).not.toHaveBeenCalled();
  });

  it('Esc 取消行内编辑（焦点在模板框里也生效）', async () => {
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: [{ name: 'g c', template: 'git status' }],
    });

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '编辑 g c' }));
    fireEvent.keyDown(screen.getByLabelText('执行内容'), { key: 'Escape' });

    expect(screen.queryByLabelText('命令名称')).toBeNull();
    expect(ipc.settingsUpdate).not.toHaveBeenCalled();
  });

  it('校验失败时在该行下方提示且不保存', async () => {
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: [
        { name: 'g c', template: 'git status' },
        { name: 'g p', template: 'git push' },
      ],
    });

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '编辑 g c' }));
    fireEvent.change(screen.getByLabelText('命令名称'), {
      target: { value: 'g p' },
    });
    fireEvent.click(screen.getByRole('button', { name: '保存' }));

    expect(screen.getByText('命令名称重复')).toBeDefined();
    expect(ipc.settingsUpdate).not.toHaveBeenCalled();
  });

  it('删除命令时同步保存新列表', async () => {
    const remaining = [{ name: 'g p', template: 'git push' }];
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: [
        { name: 'g c', template: 'git status' },
        { name: 'g p', template: 'git push' },
      ],
    });
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      custom_commands: remaining,
    });

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '删除 g c' }));

    await waitFor(() => {
      expect(ipc.settingsUpdate).toHaveBeenCalledWith({
        custom_commands: remaining,
      });
    });
  });

  it('删除其他行时取消正在编辑的行', async () => {
    const remaining = [{ name: 'g c', template: 'git status' }];
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: [
        { name: 'g c', template: 'git status' },
        { name: 'g p', template: 'git push' },
      ],
    });
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      custom_commands: remaining,
    });

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '编辑 g c' }));
    fireEvent.click(screen.getByRole('button', { name: '删除 g p' }));

    await waitFor(() => {
      expect(ipc.settingsUpdate).toHaveBeenCalledWith({
        custom_commands: remaining,
      });
    });
    expect(screen.queryByLabelText('命令名称')).toBeNull();
  });

  it('Ctrl+Enter 在名称输入框内直接保存', async () => {
    const added = { name: 'g m', template: 'git merge "$1"' };
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      custom_commands: [added],
    });

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '新增命令' }));
    fireEvent.change(screen.getByLabelText('命令名称'), {
      target: { value: 'g m' },
    });
    fireEvent.change(screen.getByLabelText('执行内容'), {
      target: { value: 'git merge "$1"' },
    });
    fireEvent.keyDown(screen.getByLabelText('命令名称'), {
      key: 'Enter',
      ctrlKey: true,
    });

    await waitFor(() => {
      expect(ipc.settingsUpdate).toHaveBeenCalledWith({
        custom_commands: [added],
      });
    });
  });

  it('达到 50 条时禁用新增命令', async () => {
    const full = Array.from({ length: 50 }, (_, index) => ({
      name: `g${index}`,
      template: 'git status',
    }));
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: full,
    });

    await openCommandsTab();

    expect(screen.getByText('50 / 50')).toBeDefined();
    expect(
      (screen.getByRole('button', { name: '新增命令' }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });

  it('保存失败时保留草稿并在行内显示后端错误', async () => {
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: [{ name: 'g c', template: 'git status' }],
    });
    vi.mocked(ipc.settingsUpdate).mockRejectedValue(
      new Error('保存失败：命令名称冲突'),
    );

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '编辑 g c' }));
    fireEvent.change(screen.getByLabelText('执行内容'), {
      target: { value: 'git stash' },
    });
    fireEvent.click(screen.getByRole('button', { name: '保存' }));

    await waitFor(() => {
      // 顶部横幅与行内各显示一次
      expect(screen.getAllByText('保存失败：命令名称冲突').length).toBe(2);
    });
    expect(
      (screen.getByLabelText('执行内容') as HTMLTextAreaElement).value,
    ).toBe('git stash');
  });

  it('保存中锁定输入，避免请求期间继续键入被丢弃', async () => {
    let resolveUpdate: ((value: Settings) => void) | undefined;
    const current = [{ name: 'g c', template: 'git status' }];
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: current,
    });
    vi.mocked(ipc.settingsUpdate).mockImplementation(
      () =>
        new Promise<Settings>((resolve) => {
          resolveUpdate = resolve;
        }),
    );

    await openCommandsTab();

    fireEvent.click(screen.getByRole('button', { name: '编辑 g c' }));
    fireEvent.click(screen.getByRole('button', { name: '保存' }));

    await waitFor(() => expect(ipc.settingsUpdate).toHaveBeenCalled());
    const nameInput = screen.getByLabelText('命令名称') as HTMLInputElement;
    const templateInput = screen.getByLabelText('执行内容') as HTMLTextAreaElement;
    expect(nameInput.disabled).toBe(true);
    expect(templateInput.disabled).toBe(true);
    expect(screen.getByText('保存中…')).toBeDefined();

    await act(async () => {
      resolveUpdate?.({ ...settings, custom_commands: current });
    });

    await waitFor(() => expect(screen.queryByLabelText('命令名称')).toBeNull());
  });

  it('首次写入命令 PATH 后提示重开终端', async () => {
    type SettingsChangedEvent = {
      payload?: { errors?: string[]; notices?: string[] };
    };
    let handler: ((event: SettingsChangedEvent) => void) | undefined;
    vi.mocked(listen).mockImplementation(
      ((event: string, callback: (event: SettingsChangedEvent) => void) => {
        if (event === 'settings://changed') handler = callback;
        return Promise.resolve(() => undefined);
      }) as unknown as typeof listen,
    );

    render(<SettingsPanel />);
    await waitFor(() => expect(screen.getByText('常规')).toBeDefined());
    await waitFor(() => expect(handler).toBeDefined());

    await act(async () => {
      handler?.({
        payload: {
          notices: [
            '已把命令目录加入 PATH，请重新打开 cmd / 终端后生效；之后增删改命令无需重启终端',
          ],
        },
      });
    });

    expect(screen.getByText(/请重新打开 cmd \/ 终端/)).toBeDefined();
  });

  async function openImportDialog(document: CommandsImportDocument) {
    vi.mocked(openDialog).mockResolvedValue('C:\\tmp\\commands.json');
    vi.mocked(ipc.commandsImportRead).mockResolvedValue(document);
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: '导入命令' }));
    });
    await waitFor(() => expect(screen.getByRole('dialog')).toBeDefined());
    return screen.getByRole('dialog');
  }

  it('导出命令时选择路径并调用后端', async () => {
    vi.mocked(ipc.settingsGet).mockResolvedValue({
      ...settings,
      custom_commands: [{ name: 'g c', template: 'git status' }],
    });
    vi.mocked(saveDialog).mockResolvedValue('C:\\tmp\\quick-commands.json');
    vi.mocked(ipc.commandsExport).mockResolvedValue(undefined);

    await openCommandsTab();
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: '导出命令' }));
    });

    await waitFor(() =>
      expect(ipc.commandsExport).toHaveBeenCalledWith('C:\\tmp\\quick-commands.json'),
    );
  });

  it('没有命令时禁用导出', async () => {
    await openCommandsTab();

    expect(
      (screen.getByRole('button', { name: '导出命令' }) as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it('默认导入策略只追加新命令，冲突保留本地', async () => {
    const local = [{ name: 'g c', template: 'git add .' }];
    const incoming = [
      { name: 'g c', template: 'git status' },
      { name: 'g m', template: 'git merge "$1"' },
    ];
    const merged = [local[0]!, incoming[1]!];
    vi.mocked(ipc.settingsGet).mockResolvedValue({ ...settings, custom_commands: local });
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({ ...settings, custom_commands: merged });

    await openCommandsTab();
    const dialog = await openImportDialog({
      commands: incoming,
      issues: [],
      shadowed: [],
    });

    expect(within(dialog).getByText(/新增 1 条/)).toBeDefined();
    expect(within(dialog).getByText('保留本地')).toBeDefined();
    expect(within(dialog).getByText('新增')).toBeDefined();

    await act(async () => {
      fireEvent.click(within(dialog).getByRole('button', { name: '确认导入' }));
    });

    await waitFor(() =>
      expect(ipc.settingsUpdate).toHaveBeenCalledWith({ custom_commands: merged }),
    );
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  it('切换为覆盖策略后同名命令以导入内容为准', async () => {
    const local = [{ name: 'g c', template: 'git add .' }];
    const incoming = [{ name: 'g c', template: 'git status' }];
    vi.mocked(ipc.settingsGet).mockResolvedValue({ ...settings, custom_commands: local });
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      custom_commands: incoming,
    });

    await openCommandsTab();
    const dialog = await openImportDialog({
      commands: incoming,
      issues: [],
      shadowed: [],
    });

    fireEvent.click(within(dialog).getByLabelText('合并，冲突用导入内容覆盖'));
    expect(within(dialog).getByText(/覆盖 1 条/)).toBeDefined();
    expect(within(dialog).getByText('覆盖')).toBeDefined();

    await act(async () => {
      fireEvent.click(within(dialog).getByRole('button', { name: '确认导入' }));
    });

    await waitFor(() =>
      expect(ipc.settingsUpdate).toHaveBeenCalledWith({ custom_commands: incoming }),
    );
  });

  it('有非法条目时整份不可导入', async () => {
    await openCommandsTab();
    const dialog = await openImportDialog({
      commands: [],
      issues: ['第 1 条：命令「g c」的执行内容不能为空'],
      shadowed: [],
    });

    expect(within(dialog).getByText(/整份文件不会被导入/)).toBeDefined();
    expect(within(dialog).getByText(/第 1 条/)).toBeDefined();
    expect(within(dialog).queryByRole('button', { name: '确认导入' })).toBeNull();

    fireEvent.click(within(dialog).getByRole('button', { name: '关闭' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(ipc.settingsUpdate).not.toHaveBeenCalled();
  });

  it('入口会覆盖系统命令时必须勾选确认', async () => {
    const incoming = [{ name: 'git', template: 'git --version' }];
    vi.mocked(ipc.settingsGet).mockResolvedValue({ ...settings, custom_commands: [] });

    await openCommandsTab();
    const dialog = await openImportDialog({
      commands: incoming,
      issues: [],
      shadowed: [
        { token: 'git', path: 'C:\\Program Files\\Git\\cmd\\git.exe' },
      ],
    });

    expect(within(dialog).getByText(/会覆盖系统中的同名命令/)).toBeDefined();
    const confirm = within(dialog).getByRole('button', {
      name: '确认导入',
    }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);

    fireEvent.click(
      within(dialog).getByLabelText('我知道这些入口会优先于系统命令'),
    );
    expect(confirm.disabled).toBe(false);
  });

  it('空导入文件不提供确认，避免误清空命令', async () => {
    await openCommandsTab();
    const dialog = await openImportDialog({
      commands: [],
      issues: [],
      shadowed: [],
    });

    expect(within(dialog).getByText(/文件里没有命令/)).toBeDefined();
    const confirm = within(dialog).getByRole('button', {
      name: '确认导入',
    }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);
  });

  it('读取导入文件失败时展示后端文案', async () => {
    vi.mocked(openDialog).mockResolvedValue('C:\\tmp\\bad.json');
    vi.mocked(ipc.commandsImportRead).mockRejectedValue(
      new Error('导入命令失败：不是有效的 JSON'),
    );

    await openCommandsTab();
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: '导入命令' }));
    });

    await waitFor(() =>
      expect(screen.getByText('导入命令失败：不是有效的 JSON')).toBeDefined(),
    );
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('本地遗留的 shell 命令不阻塞合法导入', async () => {
    const local = [{ name: 'sh', template: 'ls' }];
    const incoming = [{ name: 'g c', template: 'git status' }];
    const merged = [...local, ...incoming];
    vi.mocked(ipc.settingsGet).mockResolvedValue({ ...settings, custom_commands: local });
    vi.mocked(ipc.settingsUpdate).mockResolvedValue({
      ...settings,
      custom_commands: merged,
    });

    await openCommandsTab();
    const dialog = await openImportDialog({
      commands: incoming,
      issues: [],
      shadowed: [],
    });

    const confirm = within(dialog).getByRole('button', {
      name: '确认导入',
    }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(false);

    await act(async () => {
      fireEvent.click(confirm);
    });
    await waitFor(() =>
      expect(ipc.settingsUpdate).toHaveBeenCalledWith({ custom_commands: merged }),
    );
  });

  it('合并后与本地首词大小写冲突时禁用确认', async () => {
    const local = [{ name: 'g p', template: 'git push' }];
    vi.mocked(ipc.settingsGet).mockResolvedValue({ ...settings, custom_commands: local });

    await openCommandsTab();
    const dialog = await openImportDialog({
      commands: [{ name: 'G c', template: 'git status' }],
      issues: [],
      shadowed: [],
    });

    expect(
      within(dialog).getByText(/同一入口的命令首词大小写需一致/),
    ).toBeDefined();
    expect(
      (
        within(dialog).getByRole('button', {
          name: '确认导入',
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(true);
    expect(ipc.settingsUpdate).not.toHaveBeenCalled();
  });

  it('导入保存失败时保留弹层并显示错误', async () => {
    const incoming = [{ name: 'g c', template: 'git status' }];
    vi.mocked(ipc.settingsGet).mockResolvedValue({ ...settings, custom_commands: [] });
    vi.mocked(ipc.settingsUpdate).mockRejectedValue(
      new Error('设置不合法：命令名称冲突'),
    );

    await openCommandsTab();
    const dialog = await openImportDialog({
      commands: incoming,
      issues: [],
      shadowed: [],
    });

    await act(async () => {
      fireEvent.click(within(dialog).getByRole('button', { name: '确认导入' }));
    });

    await waitFor(() =>
      expect(
        within(screen.getByRole('dialog')).getByText('设置不合法：命令名称冲突'),
      ).toBeDefined(),
    );
    expect(screen.getByRole('dialog')).toBeDefined();
  });
});

describe('设置窗口热键页', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipc.settingsGet).mockResolvedValue(settings);
    vi.mocked(ipc.hotkeyProbe).mockImplementation(async (accelerator: string) => ({
      accelerator,
      available: true,
      reason: 'available' as const,
      message: '当前可用',
    }));
  });

  async function openHotkeyTab() {
    render(<SettingsPanel />);
    await waitFor(() => {
      expect(screen.getByText('常规')).toBeDefined();
    });
    await act(async () => {
      fireEvent.click(screen.getByText('热键'));
    });
  }

  it('进入热键页后实测三个热键的可用性', async () => {
    await openHotkeyTab();

    await waitFor(() => {
      expect(ipc.hotkeyProbe).toHaveBeenCalledWith('Super+Space');
    });
    expect(ipc.hotkeyProbe).toHaveBeenCalledWith('Alt+V');
    expect(ipc.hotkeyProbe).toHaveBeenCalledWith('Alt+Q');
  });

  it('显示可用结论', async () => {
    await openHotkeyTab();

    await waitFor(() => {
      expect(screen.getAllByText('当前可用').length).toBe(4);
    });
  });

  it('显示被占用结论', async () => {
    vi.mocked(ipc.hotkeyProbe).mockImplementation(async (accelerator: string) => ({
      accelerator,
      available: false,
      reason: 'occupied' as const,
      message: `${accelerator} 已被系统或其他程序占用`,
    }));

    await openHotkeyTab();

    await waitFor(() => {
      expect(screen.getByText('Super+Space 已被系统或其他程序占用')).toBeDefined();
    });
  });

  it('探测失败时展示后端报错信息', async () => {
    vi.mocked(ipc.hotkeyProbe).mockRejectedValue(
      new Error('无法检测热键占用：无法连接 X11'),
    );

    await openHotkeyTab();

    await waitFor(() => {
      // 四个热键都探测失败，因此有四条相同提示
      expect(screen.getAllByText('无法检测热键占用：无法连接 X11').length).toBe(4);
    });
  });

  it('点击重新检测会再次实测', async () => {
    await openHotkeyTab();

    await waitFor(() => {
      expect(ipc.hotkeyProbe).toHaveBeenCalledTimes(4);
    });

    const buttons = screen.getAllByText('重新检测');
    await act(async () => {
      fireEvent.click(buttons[0]!);
    });

    await waitFor(() => {
      expect(ipc.hotkeyProbe).toHaveBeenCalledTimes(5);
    });
  });
});

describe('设置窗口转换页', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipc.settingsGet).mockResolvedValue(settings);
  });

  it('时区标签在 UTC 与偏移之间显示空格', async () => {
    render(<SettingsPanel />);
    await waitFor(() => expect(screen.getByText('常规')).toBeDefined());

    fireEvent.click(screen.getByText('转换'));
    await waitFor(() => expect(screen.getByText('转换设置')).toBeDefined());

    expect(screen.getAllByText('UTC +8')).not.toHaveLength(0);
    expect(screen.getAllByText('UTC +0')).not.toHaveLength(0);
    expect(screen.getByRole('option', { name: 'UTC -8' })).toBeDefined();
    expect(screen.queryByText('UTC+8')).toBeNull();
  });
});

describe('设置窗口关于页', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipc.settingsGet).mockResolvedValue(settings);
    vi.mocked(ipc.hotkeyProbe).mockImplementation(async (accelerator: string) => ({
      accelerator,
      available: true,
      reason: 'available' as const,
      message: '当前可用',
    }));
    vi.mocked(ipc.hotkeySuspend).mockResolvedValue(undefined);
    vi.mocked(ipc.hotkeyResume).mockResolvedValue(undefined);
    vi.mocked(ipc.appDataDir).mockResolvedValue('C:\\Users\\me\\AppData\\Roaming\\quick');
    vi.mocked(ipc.appDataDirOpen).mockResolvedValue(undefined);
  });

  it('展示后端返回的真实数据目录', async () => {
    render(<SettingsPanel />);
    await waitFor(() => expect(screen.getByText('常规')).toBeDefined());

    fireEvent.click(screen.getByText('关于'));

    await waitFor(() => {
      expect(screen.getByText('C:\\Users\\me\\AppData\\Roaming\\quick')).toBeDefined();
    });
    // 不应再出现写死的 macOS 路径
    expect(screen.queryByText(/Library\/Application Support/)).toBeNull();
  });

  it('点击打开目录调用后端', async () => {
    render(<SettingsPanel />);
    await waitFor(() => expect(screen.getByText('常规')).toBeDefined());

    fireEvent.click(screen.getByText('关于'));
    await waitFor(() => expect(screen.getByText('打开目录')).toBeDefined());

    fireEvent.click(screen.getByText('打开目录'));

    await waitFor(() => expect(ipc.appDataDirOpen).toHaveBeenCalled());
  });
});
