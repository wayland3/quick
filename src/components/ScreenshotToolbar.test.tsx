import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { SCREENSHOT_COLORS, ScreenshotToolbar } from './ScreenshotToolbar';
import type { ScreenshotToolbarProps } from './ScreenshotToolbar';

function props(overrides: Partial<ScreenshotToolbarProps> = {}): ScreenshotToolbarProps {
  return {
    tool: 'select',
    color: SCREENSHOT_COLORS[0] ?? '#ef4444',
    stroke: 4,
    busy: false,
    canUndo: false,
    canRedo: false,
    onSelectTool: vi.fn(),
    onSelectColor: vi.fn(),
    onSelectStroke: vi.fn(),
    onUndo: vi.fn(),
    onRedo: vi.fn(),
    onPin: vi.fn(),
    onSave: vi.fn(),
    onCopy: vi.fn(),
    onCancel: vi.fn(),
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
});

describe('ScreenshotToolbar', () => {
  it('当前工具、颜色、线宽有选中态', () => {
    render(<ScreenshotToolbar {...props()} />);

    expect(
      screen.getByRole('button', { name: '选择 (V)' }).getAttribute('aria-pressed'),
    ).toBe('true');
    expect(
      screen
        .getByRole('button', { name: `颜色 ${SCREENSHOT_COLORS[0]}` })
        .getAttribute('aria-pressed'),
    ).toBe('true');
    expect(
      screen.getByRole('button', { name: '线宽 4px' }).getAttribute('aria-pressed'),
    ).toBe('true');
  });

  it('点击工具、颜色、线宽分别回调对应值', () => {
    const current = props();
    render(<ScreenshotToolbar {...current} />);

    fireEvent.click(screen.getByRole('button', { name: '矩形 (R)' }));
    expect(current.onSelectTool).toHaveBeenCalledWith('rect');

    fireEvent.click(
      screen.getByRole('button', { name: `颜色 ${SCREENSHOT_COLORS[1]}` }),
    );
    expect(current.onSelectColor).toHaveBeenCalledWith(SCREENSHOT_COLORS[1]);

    fireEvent.click(screen.getByRole('button', { name: '线宽 6px' }));
    expect(current.onSelectStroke).toHaveBeenCalledWith(6);
  });

  it('撤销/重做在栈空时禁用', () => {
    render(<ScreenshotToolbar {...props()} />);

    expect((screen.getByRole('button', { name: '撤销' }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByRole('button', { name: '重做' }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it('busy 时禁用贴图/保存/复制，取消仍可用', () => {
    const current = props({ busy: true });
    render(<ScreenshotToolbar {...current} />);

    for (const name of ['贴图', '保存', '复制']) {
      expect((screen.getByRole('button', { name }) as HTMLButtonElement).disabled).toBe(true);
    }

    fireEvent.click(screen.getByRole('button', { name: '取消' }));
    expect(current.onCancel).toHaveBeenCalled();
  });

  it('无 ResizeObserver 环境（jsdom）不崩', () => {
    expect(typeof ResizeObserver).toBe('undefined');
    render(<ScreenshotToolbar {...props()} />);
    expect(screen.getByRole('toolbar', { name: '截图工具' })).toBeDefined();
  });
});
