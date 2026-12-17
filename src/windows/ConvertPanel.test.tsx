import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { ConvertPanel } from './ConvertPanel';
import { ipc } from '../lib/ipc';

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

vi.mock('../lib/ipc', () => ({
  ipc: {
    convertQuery: vi.fn(),
    convertCopy: vi.fn(),
    convertSelection: vi.fn(),
    overlayHide: vi.fn(),
    jsonDetailShow: vi.fn(),
    jsonDetailHide: vi.fn(),
  },
}));

const mockConvertQuery = vi.mocked(ipc.convertQuery);
const mockConvertSelection = vi.mocked(ipc.convertSelection);
const mockJsonDetailShow = vi.mocked(ipc.jsonDetailShow);
const mockJsonDetailHide = vi.mocked(ipc.jsonDetailHide);

function jsonResult(value: string) {
  return {
    items: [
      { label: 'JSON', value, group: 'json' as const },
      { label: 'MD5', value: '5d41402abc4b2a76b9719d911017c592', group: 'md5' as const },
    ],
  };
}

describe('ConvertPanel', () => {
  beforeEach(() => {
    mockConvertQuery.mockReset();
    mockConvertSelection.mockReset();
    mockJsonDetailShow.mockReset();
    mockJsonDetailHide.mockReset();
    mockConvertQuery.mockResolvedValue({ items: [] });
    mockConvertSelection.mockResolvedValue(undefined);
    mockJsonDetailShow.mockResolvedValue(undefined);
    mockJsonDetailHide.mockResolvedValue(undefined);
  });

  afterEach(() => {
    cleanup();
  });

  it('结果列表正常渲染', async () => {
    mockConvertQuery.mockResolvedValue(jsonResult('{"a":1}'));
    render(<ConvertPanel />);

    await waitFor(() => {
      expect(screen.getByText('JSON')).toBeTruthy();
    });
    expect(screen.getByText('MD5')).toBeTruthy();
  });

  it('选中 JSON 结果时打开详情独立窗口', async () => {
    mockConvertQuery.mockResolvedValue(jsonResult('{"a":1}'));
    render(<ConvertPanel />);

    await waitFor(() => {
      expect(mockJsonDetailShow).toHaveBeenCalled();
    });
    const firstCall = mockJsonDetailShow.mock.calls[0];
    expect(firstCall?.[0]).toBe('{"a":1}');
  });

  it('切换到非 JSON 结果时关闭详情窗口', async () => {
    mockConvertQuery.mockResolvedValue(jsonResult('{"a":1}'));
    render(<ConvertPanel />);

    await waitFor(() => {
      expect(mockJsonDetailShow).toHaveBeenCalled();
    });

    mockJsonDetailHide.mockClear();
    fireEvent.click(screen.getByText('MD5'));

    await waitFor(() => {
      expect(mockJsonDetailHide).toHaveBeenCalled();
    });
  });

  it('详情在独立窗口，浮层列表宽度不受影响', async () => {
    mockConvertQuery.mockResolvedValue(jsonResult('{"a":1}'));
    const { container } = render(<ConvertPanel />);

    await waitFor(() => {
      expect(screen.getByText('JSON')).toBeTruthy();
    });

    // 浮层内不再内嵌详情面板
    expect(container.querySelector('.qw-json-detail')).toBeNull();
    expect(container.querySelector('.qw-json-window')).toBeNull();
  });

  it('方向键可以切换选中项', async () => {
    mockConvertQuery.mockResolvedValue(jsonResult('{"a":1}'));
    const { container } = render(<ConvertPanel />);

    await waitFor(() => {
      expect(screen.getByText('JSON')).toBeTruthy();
    });

    const section = container.querySelector('.qw-panel') as HTMLElement;
    fireEvent.keyDown(section, { key: 'ArrowDown' });

    await waitFor(() => {
      expect(mockJsonDetailHide).toHaveBeenCalled();
    });
  });

  it('快速切换结果时等待旧详情显示完成后再隐藏', async () => {
    let finishShow: () => void = () => undefined;
    mockJsonDetailShow.mockReturnValue(new Promise<void>((resolve) => {
      finishShow = resolve;
    }));
    mockConvertQuery.mockResolvedValue(jsonResult('{"a":1}'));
    render(<ConvertPanel />);
    await waitFor(() => expect(mockJsonDetailShow).toHaveBeenCalled());

    mockJsonDetailHide.mockClear();
    fireEvent.click(screen.getByText('MD5'));
    expect(mockJsonDetailHide).not.toHaveBeenCalled();
    await act(async () => finishShow());
    await waitFor(() => expect(mockJsonDetailHide).toHaveBeenCalledTimes(1));
  });

  it('上报当前高亮结果用于链式转换', async () => {
    mockConvertQuery.mockResolvedValue(jsonResult('{"a":1}'));
    const { container, unmount } = render(<ConvertPanel />);

    await waitFor(() =>
      expect(mockConvertSelection).toHaveBeenLastCalledWith('{"a":1}'),
    );

    fireEvent.keyDown(container.querySelector('.qw-panel') as HTMLElement, {
      key: 'ArrowDown',
    });
    await waitFor(() =>
      expect(mockConvertSelection).toHaveBeenLastCalledWith(
        '5d41402abc4b2a76b9719d911017c592',
      ),
    );

    unmount();
    await waitFor(() => expect(mockConvertSelection).toHaveBeenLastCalledWith(null));
  });

  it('查询未返回前不显示「暂无结果」空态', async () => {
    let finishQuery: (value: { items: [] }) => void = () => undefined;
    mockConvertQuery.mockReturnValue(
      new Promise<{ items: [] }>((resolve) => {
        finishQuery = resolve;
      }),
    );
    render(<ConvertPanel />);

    expect(screen.queryByText('暂无结果')).toBeNull();
    expect(screen.getByText('转换中…')).toBeTruthy();

    await act(async () => finishQuery({ items: [] }));
    await waitFor(() => expect(screen.queryByText('转换中…')).toBeNull());
  });

  it('首次挂载立即查询，不等待输入防抖', async () => {
    render(<ConvertPanel />);
    expect(mockConvertQuery).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(screen.queryByText('转换中…')).toBeNull());
  });

  it('用户已输入时迟到的划词预填不覆盖输入', async () => {
    const onPrefillConsumed = vi.fn();
    const { rerender } = render(
      <ConvertPanel prefill="" onPrefillConsumed={onPrefillConsumed} />,
    );
    await waitFor(() => expect(mockConvertQuery).toHaveBeenCalled());

    const input = screen.getByLabelText('转换输入') as HTMLInputElement;
    fireEvent.change(input, { target: { value: 'typed' } });
    rerender(
      <ConvertPanel prefill="late selection" onPrefillConsumed={onPrefillConsumed} />,
    );

    expect(input.value).toBe('typed');
    expect(onPrefillConsumed).toHaveBeenCalledTimes(1);
  });

  it('主浮层卸载时不覆盖详情窗口的失焦策略', async () => {
    mockConvertQuery.mockResolvedValue(jsonResult('{"a":1}'));
    const view = render(<ConvertPanel />);
    await waitFor(() => expect(mockJsonDetailShow).toHaveBeenCalled());
    mockJsonDetailHide.mockClear();

    view.unmount();
    await act(async () => Promise.resolve());
    expect(mockJsonDetailHide).not.toHaveBeenCalled();
  });
});
