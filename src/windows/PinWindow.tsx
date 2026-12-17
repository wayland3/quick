import { useCallback, useEffect, useRef, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { ipc } from '../lib/ipc';

const LABEL_PREFIX = 'pin-';

/** 从窗口 label（pin-<id>）解析贴图 id */
function pinIdFromLabel(label: string): number {
  if (!label.startsWith(LABEL_PREFIX)) return 0;
  const value = Number.parseInt(label.slice(LABEL_PREFIX.length), 10);
  return Number.isFinite(value) ? value : 0;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : '贴图加载失败';
}

/**
 * 贴图窗口
 *
 * 后端已按物理像素把窗口铺成图像大小，这里只负责铺满、报告首帧就绪、
 * Esc 关闭和拖动移动。窗口始终置顶，不参与浮层状态机。
 */
export function PinWindow() {
  const [src, setSrc] = useState('');
  const [error, setError] = useState('');
  const imgRef = useRef<HTMLImageElement>(null);
  const pinIdRef = useRef(0);

  useEffect(() => {
    const id = pinIdFromLabel(getCurrentWindow().label);
    pinIdRef.current = id;
    if (!id) {
      setError('贴图参数无效');
      return;
    }
    let disposed = false;
    ipc
      .pinPayload(id)
      .then((payload) => {
        if (disposed) return;
        if (!payload) {
          setError('贴图已失效');
          return;
        }
        setSrc(`data:image/png;base64,${payload.png_base64}`);
      })
      .catch((reason) => {
        if (!disposed) setError(errorMessage(reason));
      });
    return () => {
      disposed = true;
    };
  }, []);

  // 首帧解码完成后再让后端显示窗口，避免白屏
  useEffect(() => {
    if (!src) return;
    const img = imgRef.current;
    const id = pinIdRef.current;
    if (!img || !id) return;
    let disposed = false;
    const ready = () => {
      if (!disposed) ipc.pinReady(id).catch(() => undefined);
    };
    if (typeof img.decode === 'function') {
      img.decode().then(ready).catch(ready);
    } else {
      ready();
    }
    return () => {
      disposed = true;
    };
  }, [src]);

  // Esc 只在贴图窗口聚焦时才会收到
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      const id = pinIdRef.current;
      if (id) ipc.pinClose(id).catch(() => undefined);
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  const startDrag = useCallback((event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    getCurrentWindow()
      .startDragging()
      .catch(() => undefined);
  }, []);

  return (
    <div
      className="relative h-screen w-screen cursor-move select-none overflow-hidden bg-black"
      style={{
        boxShadow:
          '0 0 0 1px rgba(0, 0, 0, 0.45), inset 0 0 0 1px rgba(255, 255, 255, 0.35)',
      }}
      onPointerDown={startDrag}
      onContextMenu={(event) => event.preventDefault()}
    >
      {src ? (
        <img
          ref={imgRef}
          src={src}
          alt=""
          draggable={false}
          className="pointer-events-none h-full w-full"
        />
      ) : null}
      {error ? (
        <div className="flex h-full w-full items-center justify-center bg-[var(--surface)] px-2 text-center text-xs text-[var(--danger)]">
          {error}
        </div>
      ) : null}
    </div>
  );
}