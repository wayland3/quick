import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { LauncherPanel } from './LauncherPanel';
import { ipc } from '../lib/ipc';
import type { LauncherItem, LauncherQueryResult } from '../lib/launcher';

vi.mock('../lib/ipc', () => ({
  ipc: {
    launcherQuery: vi.fn(),
    launcherExecute: vi.fn(),
  },
}));

vi.mock('@tauri-apps/api/core', () => ({
  convertFileSrc: vi.fn((path: string) => `asset://${path}`),
}));

const results: LauncherItem[] = [
  {
    key: 'chrome.exe',
    title: 'Google Chrome',
    subtitle: 'C:\\Apps\\chrome.exe',
    kind: 'app',
    icon: null,
    score: 0.9,
  },
  {
    key: 'canary.exe',
    title: 'Chrome Canary',
    subtitle: 'C:\\Apps\\canary.exe',
    kind: 'app',
    icon: null,
    score: 0.8,
  },
];

function mockResult(result: LauncherQueryResult) {
  vi.mocked(ipc.launcherQuery).mockResolvedValue(result);
}

describe('启动器面板', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockResult({ items: results, hint: null });
    vi.mocked(ipc.launcherExecute).mockResolvedValue(undefined);
  });

  it('展示分组与结果，键盘移动后选中第二项', async () => {
    render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('Google Chrome')).toBeTruthy());
    expect(screen.getByText('应用')).toBeTruthy();
    expect(screen.getByText('Chrome Canary')).toBeTruthy();

    const input = screen.getByLabelText('搜索应用');
    fireEvent.keyDown(input, { key: 'ArrowDown' });
    const options = screen.getAllByRole('option');
    expect(options[1]?.getAttribute('aria-selected')).toBe('true');
  });

  it('查询失败时在底部提示且不崩溃', async () => {
    vi.mocked(ipc.launcherQuery).mockRejectedValue(new Error('数据库操作失败'));
    render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('数据库操作失败')).toBeTruthy());
  });

  it('Enter 打开选中应用并调用 launcher_execute', async () => {
    render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('Google Chrome')).toBeTruthy());
    fireEvent.keyDown(screen.getByLabelText('搜索应用'), { key: 'Enter' });

    await waitFor(() =>
      expect(ipc.launcherExecute).toHaveBeenCalledWith('chrome.exe', false),
    );
  });

  it('Enter 执行内置命令并调用 launcher_execute', async () => {
    // 回归：前端曾把 command 类结果拦在本地提示里，导致 `> 命令` 永远不生效
    mockResult({
      items: [
        {
          key: 'cmd:锁屏',
          title: '锁屏',
          subtitle: '锁定屏幕',
          kind: 'command',
          icon: null,
          score: 1,
        },
      ],
      hint: null,
    });
    render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('锁屏')).toBeTruthy());
    fireEvent.keyDown(screen.getByLabelText('搜索应用'), { key: 'Enter' });

    await waitFor(() =>
      expect(ipc.launcherExecute).toHaveBeenCalledWith('cmd:锁屏', false),
    );
  });

  it('计算行置顶并显示等号徽章，混排不显示分组标签', async () => {
    mockResult({
      items: [
        {
          key: 'calc:2+2',
          title: '4',
          subtitle: '复制计算结果',
          kind: 'calc',
          icon: null,
          score: 1,
        },
        {
          key: 'chrome.exe',
          title: 'Google Chrome',
          subtitle: null,
          kind: 'app',
          icon: null,
          score: 0.9,
        },
      ],
      hint: null,
    });
    const { container } = render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('4')).toBeTruthy());
    const badges = container.querySelectorAll('.qw-row-icon-badge');
    expect(badges[0]?.textContent).toBe('=');
    expect(screen.queryByText('计算')).toBeNull();
    expect(screen.queryByText('应用')).toBeNull();
  });

  it('Enter 复制计算结果，Ctrl+Enter 保持浮层', async () => {
    mockResult({
      items: [
        {
          key: 'calc:2+2',
          title: '4',
          subtitle: '复制计算结果',
          kind: 'calc',
          icon: null,
          score: 1,
        },
      ],
      hint: null,
    });
    render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('4')).toBeTruthy());
    const input = screen.getByLabelText('搜索应用');
    fireEvent.keyDown(input, { key: 'Enter' });
    await waitFor(() =>
      expect(ipc.launcherExecute).toHaveBeenCalledWith('calc:2+2', false),
    );

    fireEvent.keyDown(input, { key: 'Enter', ctrlKey: true });
    await waitFor(() =>
      expect(ipc.launcherExecute).toHaveBeenCalledWith('calc:2+2', true),
    );
  });

  it('有图标的条目渲染图标，无图标回退占位符号', async () => {
    mockResult({
      items: [
        {
          key: 'chrome.exe',
          title: 'Google Chrome',
          subtitle: null,
          kind: 'app',
          icon: 'C:\\Data\\icons\\ab\\hash.png',
          score: 0.9,
        },
        {
          key: 'canary.exe',
          title: 'Chrome Canary',
          subtitle: null,
          kind: 'app',
          icon: null,
          score: 0.8,
        },
        {
          key: 'cmd:锁屏',
          title: '锁屏',
          subtitle: '锁定屏幕',
          kind: 'command',
          icon: null,
          score: 1,
        },
      ],
      hint: null,
    });
    const { container } = render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('Google Chrome')).toBeTruthy());
    const img = container.querySelector<HTMLImageElement>('img.qw-row-icon-img');
    expect(img?.src).toBe('asset://C:\\Data\\icons\\ab\\hash.png');
    // 无图标的应用与命令条目回退占位符号
    const icons = container.querySelectorAll('.qw-row-icon');
    expect(icons[0]?.textContent).toBe('▣');
    expect(icons[1]?.textContent).toBe('⌘');
  });

  it('搜索品牌图标固定尺寸，翻译和自定义引擎使用图标列徽章', async () => {
    mockResult({
      items: [
        {
          key: 'search:0:query', title: 'Google', subtitle: null,
          kind: 'search', icon: null, score: 0,
        },
        {
          key: 'search:1:query', title: '百度', subtitle: null,
          kind: 'search', icon: null, score: 0,
        },
        {
          key: 'translate:query', title: '释义', subtitle: null,
          kind: 'translate', icon: null, score: 0,
        },
        {
          key: 'search:2:query', title: 'DuckDuckGo', subtitle: null,
          kind: 'search', icon: null, score: 0,
        },
      ],
      hint: null,
    });
    const { container } = render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('百度')).toBeTruthy());
    const brandIcons = container.querySelectorAll('svg.qw-row-brand');
    expect(brandIcons).toHaveLength(2);
    for (const icon of brandIcons) {
      expect(icon.getAttribute('width')).toBe('24');
      expect(icon.getAttribute('height')).toBe('24');
    }
    const badges = container.querySelectorAll('.qw-row-icon-badge');
    expect([...badges].map((badge) => badge.textContent)).toEqual(['译', 'D']);
  });

  it('浏览器翻译行使用品牌图标，回车执行 translate-web key', async () => {
    mockResult({
      items: [
        {
          key: 'translate-web:how are you',
          title: 'Google 翻译',
          subtitle: '翻译成中文 · 在浏览器中打开',
          kind: 'translate-web',
          icon: null,
          score: 0,
        },
      ],
      hint: null,
    });
    const { container } = render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('Google 翻译')).toBeTruthy());
    // 品牌图标（24×24 svg），不是本地翻译的实心徽章
    const brand = container.querySelector('svg.qw-row-brand');
    expect(brand?.getAttribute('width')).toBe('24');
    expect(container.querySelector('.qw-row-icon-badge')).toBeNull();
    // 混排工具行：不显示分组标签
    expect(screen.queryByText('翻译')).toBeNull();

    fireEvent.keyDown(screen.getByLabelText('搜索应用'), { key: 'Enter' });
    await waitFor(() =>
      expect(ipc.launcherExecute).toHaveBeenCalledWith('translate-web:how are you', false),
    );
  });

  it('打开失败时底部显示错误且面板保留', async () => {
    vi.mocked(ipc.launcherExecute).mockRejectedValue(
      new Error('无法打开该应用，请确认它仍然安装'),
    );
    render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('Google Chrome')).toBeTruthy());
    fireEvent.keyDown(screen.getByLabelText('搜索应用'), { key: 'Enter' });

    await waitFor(() =>
      expect(screen.getByText('无法打开该应用，请确认它仍然安装')).toBeTruthy(),
    );
    expect(screen.getByLabelText('搜索应用')).toBeTruthy();
  });

  it('接收到划词预填时替换查询词并消费', async () => {
    const onPrefillConsumed = vi.fn();
    const { rerender } = render(
      <LauncherPanel prefill="" onPrefillConsumed={onPrefillConsumed} />,
    );

    await waitFor(() => expect(ipc.launcherQuery).toHaveBeenCalled());
    rerender(<LauncherPanel prefill="machine learning" onPrefillConsumed={onPrefillConsumed} />);

    const input = screen.getByLabelText('搜索应用') as HTMLInputElement;
    expect(input.value).toBe('machine learning');
    expect(onPrefillConsumed).toHaveBeenCalledTimes(1);
    await waitFor(() =>
      expect(ipc.launcherQuery).toHaveBeenLastCalledWith('machine learning', 12, true),
    );
  });

  it('首次挂载立即查询，不等待输入防抖', async () => {
    render(<LauncherPanel />);
    expect(ipc.launcherQuery).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(screen.getByText('Google Chrome')).toBeTruthy());
  });

  it('用户已输入时迟到的划词预填不覆盖输入', async () => {
    const onPrefillConsumed = vi.fn();
    const { rerender } = render(
      <LauncherPanel prefill="" onPrefillConsumed={onPrefillConsumed} />,
    );
    await waitFor(() => expect(ipc.launcherQuery).toHaveBeenCalled());

    const input = screen.getByLabelText('搜索应用') as HTMLInputElement;
    fireEvent.change(input, { target: { value: 'typed' } });
    rerender(
      <LauncherPanel prefill="late selection" onPrefillConsumed={onPrefillConsumed} />,
    );

    expect(input.value).toBe('typed');
    expect(onPrefillConsumed).toHaveBeenCalledTimes(1);
  });

  it('执行中重复按 Enter 只触发一次打开', async () => {
    let resolveLaunch: () => void = () => undefined;
    vi.mocked(ipc.launcherExecute).mockReturnValue(
      new Promise<void>((resolve) => {
        resolveLaunch = resolve;
      }),
    );
    render(<LauncherPanel />);

    await waitFor(() => expect(screen.getByText('Google Chrome')).toBeTruthy());
    const input = screen.getByLabelText('搜索应用');
    fireEvent.keyDown(input, { key: 'Enter' });
    fireEvent.keyDown(input, { key: 'Enter' });

    expect(ipc.launcherExecute).toHaveBeenCalledTimes(1);
    resolveLaunch();
  });
});
