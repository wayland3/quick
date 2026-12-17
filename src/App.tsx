import { useEffect, useRef, useState } from 'react';
import { ipc } from './lib/ipc';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { ClipboardPanel } from './windows/ClipboardPanel';
import { LauncherPanel } from './windows/LauncherPanel';
import { ConvertPanel } from './windows/ConvertPanel';
import type { ConvertPanelRef } from './windows/ConvertPanel';
import { SettingsPanel } from './windows/SettingsPanel';
import { JsonDetailPanel } from './windows/JsonDetailPanel';
import { ScreenshotOverlay } from './windows/ScreenshotOverlay';
import { PinWindow } from './windows/PinWindow';
import { applyTheme } from './lib/theme';
import type { Theme } from './lib/theme';

/** 退场动画时长：与后端 OVERLAY_HIDE_ANIMATION_MS 及 CSS `qw-overlay-out` 一致 */
const OVERLAY_EXIT_ANIMATION_MS = 90;

function App() {
  const [toast, setToast] = useState<{ message: string; level: string } | null>(null);
  const [mode, setMode] = useState<string>('');
  // 隐藏时保留面板挂载，播放退场动画后再卸载
  const [closing, setClosing] = useState(false);
  // 每次显示递增，保证快速连按（上次退场未结束又显示）时入场动画仍会重播
  const [showCycle, setShowCycle] = useState(0);
  const [convertPrefill, setConvertPrefill] = useState<string>('');
  const [launcherPrefill, setLauncherPrefill] = useState<string>('');
  // 同步初始化，避免首帧渲染错误内容
  const [isSettingsWindow] = useState(() => getCurrentWindow().label === 'settings');
  const [isJsonDetailWindow] = useState(() => getCurrentWindow().label === 'json-detail');
  const [isScreenshotWindow] = useState(() => getCurrentWindow().label === 'screenshot');
  const [isPinWindow] = useState(() => getCurrentWindow().label.startsWith('pin-'));
  const convertPanelRef = useRef<ConvertPanelRef>(null);
  const exitTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (!toast) return;
    const timer = window.setTimeout(() => setToast(null), 4000);
    return () => window.clearTimeout(timer);
  }, [toast]);

  useEffect(() => {
    // 启动时读取设置并应用初始主题（两个窗口都需要）
    ipc.settingsGet()
      .then((settings) => applyTheme(settings.theme as Theme))
      .catch(() => undefined);

    // 浮层相关监听只在 overlay 窗口注册。
    // 后端 `app.emit` 会广播到所有窗口，设置窗口若也注册这些监听，
    // 会误调 `overlay_show` 导致设置窗口被当作浮层显示。
    if (!isSettingsWindow && !isJsonDetailWindow && !isScreenshotWindow && !isPinWindow) {
      // 监听 overlay://shown 事件（浮层显示后）
      const unlistenShown = listen<string>('overlay://shown', (event) => {
        if (exitTimerRef.current !== null) {
          window.clearTimeout(exitTimerRef.current);
          exitTimerRef.current = null;
        }
        setClosing(false);
        setShowCycle((cycle) => cycle + 1);
        setMode(event.payload);
      });

      // 监听 overlay://hidden 事件（浮层开始隐藏）
      // 先播放退场动画，再卸载面板；窗口在后端延时后隐藏，透明窗口不会闪烁
      const unlistenHidden = listen('overlay://hidden', () => {
        setClosing(true);
        if (exitTimerRef.current !== null) {
          window.clearTimeout(exitTimerRef.current);
        }
        exitTimerRef.current = window.setTimeout(() => {
          exitTimerRef.current = null;
          setMode('');
          setClosing(false);
          setLauncherPrefill('');
          setConvertPrefill('');
        }, OVERLAY_EXIT_ANIMATION_MS);
      });

      // 监听启动器预填事件（划词读取完成后，浮层已显示）
      const unlistenLauncherPrefill = listen<string>('launcher://prefill', (event) => {
        const text = event.payload;
        if (text) {
          setLauncherPrefill(text);
        }
      });

      // 监听转换预填事件（划词读取完成后，浮层已显示）
      const unlistenConvertPrefill = listen<string>('convert://prefill', (event) => {
        const text = event.payload;
        if (text) {
          setConvertPrefill(text);
        }
      });

      // setup 阶段的注册失败事件早于本监听器建立，无法接收；改为挂载后主动拉取状态
      const showFailedHotkeys = () => {
        ipc
          .hotkeyStatus()
          .then((status) => {
            if (status.failed.length > 0) {
              const keys = status.failed.map((item) => item.accelerator).join('、');
              setToast({
                message: `热键 ${keys} 已被其他程序占用，可在设置中改绑`,
                level: 'info',
              });
            }
          })
          .catch(() => undefined);
      };
      showFailedHotkeys();

      // Esc 键隐藏浮层
      const handleKeyDown = (e: KeyboardEvent) => {
        if (e.key === 'Escape') {
          ipc.overlayHide().catch(console.error);
        }
      };
      window.addEventListener('keydown', handleKeyDown);

      return () => {
        if (exitTimerRef.current !== null) {
          window.clearTimeout(exitTimerRef.current);
          exitTimerRef.current = null;
        }
        unlistenShown.then(f => f());
        unlistenHidden.then(f => f());
        unlistenLauncherPrefill.then(f => f());
        unlistenConvertPrefill.then(f => f());
        window.removeEventListener('keydown', handleKeyDown);
      };
    }

    // 以下监听两个窗口共享
    const unlistenInsertError = listen<{ code: string; message: string }>(
      'clipboard://insert-error',
      (event) => {
        const message = event.payload?.message || '剪贴板记录失败';
        setToast({ message, level: 'error' });
      },
    );

    const unlistenToast = listen<{ level?: string; message?: string }>(
      'app://toast',
      (event) => {
        const message = event.payload?.message;
        if (!message) return;
        setToast({ message, level: event.payload?.level ?? 'info' });
      },
    );

    const unlistenHotkeyFailed = listen<{ accelerator?: string }>(
      'hotkey://failed',
      (event) => {
        const accelerator = event.payload?.accelerator;
        if (!accelerator) return;
        setToast({
          message: `热键 ${accelerator} 已被其他程序占用，可在设置中改绑`,
          level: 'info',
        });
      },
    );

    const unlistenSettingsChanged = listen<{
      keys: string[];
      failed: string[];
      errors: string[];
      notices?: string[];
    }>('settings://changed', (event) => {
      const keys = event.payload?.keys ?? [];
      const failed = event.payload?.failed ?? [];
      const errors = event.payload?.errors ?? [];
      const notices = event.payload?.notices ?? [];

      if (keys.includes('theme')) {
        ipc.settingsGet()
          .then((settings) => applyTheme(settings.theme as Theme))
          .catch(() => undefined);
      }

      const messages: string[] = [];
      if (failed.length > 0) {
        messages.push(`热键 ${failed.join('、')} 已被其他程序占用`);
      }
      if (errors.length > 0) {
        messages.push(...errors);
      }
      if (notices.length > 0) {
        messages.push(...notices);
      }
      if (messages.length > 0) {
        setToast({ message: messages.join('；'), level: 'info' });
      }
    });

    return () => {
      unlistenInsertError.then(f => f());
      unlistenToast.then(f => f());
      unlistenHotkeyFailed.then(f => f());
      unlistenSettingsChanged.then(f => f());
    };
  }, [isSettingsWindow, isJsonDetailWindow, isScreenshotWindow, isPinWindow]);

  // 贴图窗口独立渲染：只有图像、拖动和 Esc
  if (isPinWindow) {
    return <PinWindow />;
  }

  // 截图窗口独立渲染：布局铺满显示器，不参与浮层状态机
  if (isScreenshotWindow) {
    return <ScreenshotOverlay />;
  }

  // 如果是设置窗口，直接渲染设置面板
  if (isSettingsWindow) {
    return <SettingsPanel />;
  }

  // 如果是 JSON 详情独立窗口，渲染详情面板
  if (isJsonDetailWindow) {
    return <JsonDetailPanel />;
  }

  return (
    <main
      className={closing ? 'qw-root qw-root--closing' : 'qw-root'}
      // 窗口四周的透明留白用于绘制阴影；点在留白上等同点在面板外，按失焦语义关闭
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          ipc.overlayHide().catch(console.error);
        }
      }}
    >
      {toast && (
        <div
          role="alert"
          className={
            toast.level === 'error'
              ? 'fixed bottom-4 left-1/2 -translate-x-1/2 rounded-sm border-l-2 border-[var(--danger)] bg-[var(--surface)] px-4 py-2 text-sm text-[var(--danger)] shadow-sm'
              : 'fixed bottom-4 left-1/2 -translate-x-1/2 rounded-sm border-l-2 border-[var(--accent)] bg-[var(--surface)] px-4 py-2 text-sm text-[var(--text)] shadow-sm'
          }
        >
          {toast.message}
        </div>
      )}

      {mode === 'clipboard' ? (
        <ClipboardPanel key={showCycle} />
      ) : mode === 'launcher' ? (
        <LauncherPanel
          key={showCycle}
          prefill={launcherPrefill}
          onPrefillConsumed={() => setLauncherPrefill('')}
        />
      ) : mode === 'convert' ? (
        <ConvertPanel
          key={showCycle}
          ref={convertPanelRef}
          prefill={convertPrefill}
          onPrefillConsumed={() => setConvertPrefill('')}
        />
      ) : null}
    </main>
  );
}

export default App;
