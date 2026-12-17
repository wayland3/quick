import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, waitFor } from '@testing-library/react';
import { PinWindow } from './PinWindow';
import { ipc } from '../lib/ipc';

vi.mock('../lib/ipc', () => ({
  ipc: {
    pinPayload: vi.fn(),
    pinReady: vi.fn(),
    pinClose: vi.fn(),
  },
}));

const startDragging = vi.fn().mockResolvedValue(undefined);

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({ label: 'pin-3', startDragging }),
}));

describe('贴图窗口', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipc.pinPayload).mockResolvedValue({
      pin_id: 3,
      png_base64: 'AAAA',
      width: 100,
      height: 80,
    });
    vi.mocked(ipc.pinReady).mockResolvedValue(undefined);
    vi.mocked(ipc.pinClose).mockResolvedValue(undefined);
  });

  it('按 label 拉取图像并报告首帧就绪', async () => {
    render(<PinWindow />);
    await waitFor(() => expect(ipc.pinPayload).toHaveBeenCalledWith(3));
    await waitFor(() => expect(ipc.pinReady).toHaveBeenCalledWith(3));
  });

  it('Esc 关闭当前贴图', async () => {
    render(<PinWindow />);
    await waitFor(() => expect(ipc.pinPayload).toHaveBeenCalledWith(3));
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(ipc.pinClose).toHaveBeenCalledWith(3);
  });

  it('左键按下开始拖动窗口', async () => {
    const { container } = render(<PinWindow />);
    await waitFor(() => expect(ipc.pinPayload).toHaveBeenCalled());
    fireEvent(
      container.firstElementChild as Element,
      new MouseEvent('pointerdown', { bubbles: true, button: 0 }),
    );
    expect(startDragging).toHaveBeenCalled();
  });
});