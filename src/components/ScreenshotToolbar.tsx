import { useEffect, useRef } from 'react';
import type { SyntheticEvent } from 'react';

export type Tool = 'select' | 'rect' | 'ellipse' | 'arrow' | 'pen' | 'text' | 'mosaic';

/** 标注可选颜色 */
export const SCREENSHOT_COLORS = [
  '#ef4444',
  '#f97316',
  '#eab308',
  '#22c55e',
  '#3b82f6',
  '#a855f7',
  '#111827',
  '#f9fafb',
];

/** 标注可选线宽（CSS px） */
export const SCREENSHOT_WIDTHS = [2, 4, 6];

export const DEFAULT_SCREENSHOT_COLOR = SCREENSHOT_COLORS[0] ?? '#ef4444';
export const DEFAULT_SCREENSHOT_STROKE = SCREENSHOT_WIDTHS[1] ?? 4;

/** 工具条测量完成前的兜底尺寸（与两行布局的实际大小接近，避免首帧跑到屏幕外） */
export const DEFAULT_TOOLBAR_SIZE = { width: 580, height: 78 };

type IconName =
  | Tool
  | 'undo'
  | 'redo'
  | 'pin'
  | 'save'
  | 'copy'
  | 'close';

const TOOLS: Array<{ id: Tool; icon: IconName; title: string }> = [
  { id: 'select', icon: 'select', title: '选择 (V)' },
  { id: 'rect', icon: 'rect', title: '矩形 (R)' },
  { id: 'ellipse', icon: 'ellipse', title: '椭圆 (E)' },
  { id: 'arrow', icon: 'arrow', title: '箭头 (A)' },
  { id: 'pen', icon: 'pen', title: '画笔 (P)' },
  { id: 'text', icon: 'text', title: '文字 (T)' },
  { id: 'mosaic', icon: 'mosaic', title: '马赛克 (M)' },
];

/** 线性图标：不用 ▭ ◯ ↗ 等字形，避免 Windows 下字形尺寸/基线不一致 */
function Icon({ name }: { name: IconName }) {
  switch (name) {
    case 'select':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M5 3l6.5 17 2.3-6.2L20 11.5z" />
        </svg>
      );
    case 'rect':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <rect x="4" y="5" width="16" height="14" rx="1.5" />
        </svg>
      );
    case 'ellipse':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <ellipse cx="12" cy="12" rx="8" ry="6" />
        </svg>
      );
    case 'arrow':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M5 19L19 5M12 5h7v7" />
        </svg>
      );
    case 'pen':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M4 20l4.2-1 9.3-9.3-3.2-3.2L5 15.8z" />
          <path d="M14.3 6.5l3.2 3.2" />
        </svg>
      );
    case 'text':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M5 6h14M12 6v13M9 19h6" />
        </svg>
      );
    case 'mosaic':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <rect x="4" y="4" width="7" height="7" rx="1" />
          <rect x="13" y="4" width="7" height="7" rx="1" />
          <rect x="4" y="13" width="7" height="7" rx="1" />
          <rect x="13" y="13" width="7" height="7" rx="1" />
        </svg>
      );
    case 'undo':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M9 14L4 9l5-5" />
          <path d="M4 9h9a6 6 0 0 1 0 12h-3" />
        </svg>
      );
    case 'redo':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M15 14l5-5-5-5" />
          <path d="M20 9h-9a6 6 0 0 0 0 12h3" />
        </svg>
      );
    case 'pin':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M9 3h6l-1 6 4 4H6l4-4z" />
          <path d="M12 13v8" />
        </svg>
      );
    case 'save':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M12 3v12M8 11l4 4 4-4M5 20h14" />
        </svg>
      );
    case 'copy':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <rect x="9" y="9" width="11" height="11" rx="1.5" />
          <path d="M5 15V5a1 1 0 0 1 1-1h10" />
        </svg>
      );
    case 'close':
      return (
        <svg className="qw-shot-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M6 6l12 12M18 6L6 18" />
        </svg>
      );
  }
}

export interface ScreenshotToolbarProps {
  tool: Tool;
  color: string;
  stroke: number;
  busy: boolean;
  canUndo: boolean;
  canRedo: boolean;
  onSelectTool: (tool: Tool) => void;
  onSelectColor: (color: string) => void;
  onSelectStroke: (stroke: number) => void;
  onUndo: () => void;
  onRedo: () => void;
  onPin: () => void;
  onSave: () => void;
  onCopy: () => void;
  onCancel: () => void;
  /** 上报实测尺寸：位置计算用它，不再硬编码工具条大小 */
  onSize?: (size: { width: number; height: number }) => void;
}

export function ScreenshotToolbar({
  tool,
  color,
  stroke,
  busy,
  canUndo,
  canRedo,
  onSelectTool,
  onSelectColor,
  onSelectStroke,
  onUndo,
  onRedo,
  onPin,
  onSave,
  onCopy,
  onCancel,
  onSize,
}: ScreenshotToolbarProps) {
  const ref = useRef<HTMLDivElement>(null);
  const onSizeRef = useRef(onSize);
  onSizeRef.current = onSize;

  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const report = () => {
      const width = element.offsetWidth;
      const height = element.offsetHeight;
      if (width > 0 && height > 0) onSizeRef.current?.({ width, height });
    };
    report();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(report);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const stop = (event: SyntheticEvent) => event.stopPropagation();

  return (
    <div
      ref={ref}
      className="qw-shot-toolbar"
      role="toolbar"
      aria-label="截图工具"
      onPointerDown={stop}
      onPointerUp={stop}
      onDoubleClick={stop}
    >
      <div className="qw-shot-row qw-shot-row--main">
        <div className="qw-shot-group">
          {TOOLS.map((item) => (
            <button
              key={item.id}
              type="button"
              title={item.title}
              aria-label={item.title}
              aria-pressed={tool === item.id}
              className="qw-shot-button"
              onClick={() => onSelectTool(item.id)}
            >
              <Icon name={item.icon} />
            </button>
          ))}
        </div>

        <span className="qw-shot-sep" />

        <div className="qw-shot-group">
          <button
            type="button"
            title="撤销 (Ctrl+Z)"
            aria-label="撤销"
            className="qw-shot-button"
            disabled={!canUndo}
            onClick={onUndo}
          >
            <Icon name="undo" />
          </button>
          <button
            type="button"
            title="重做 (Ctrl+Shift+Z)"
            aria-label="重做"
            className="qw-shot-button"
            disabled={!canRedo}
            onClick={onRedo}
          >
            <Icon name="redo" />
          </button>
        </div>

        <div className="qw-shot-actions">
          <button type="button" className="qw-shot-action" disabled={busy} onClick={onPin}>
            <Icon name="pin" />
            贴图
          </button>
          <button type="button" className="qw-shot-action" disabled={busy} onClick={onSave}>
            <Icon name="save" />
            保存
          </button>
          <button
            type="button"
            className="qw-shot-action qw-shot-action--primary"
            disabled={busy}
            onClick={onCopy}
          >
            <Icon name="copy" />
            复制
          </button>
          <button
            type="button"
            title="取消 (Esc)"
            aria-label="取消"
            className="qw-shot-button qw-shot-button--close"
            onClick={onCancel}
          >
            <Icon name="close" />
          </button>
        </div>
      </div>

      <div className="qw-shot-row">
        <div className="qw-shot-swatches">
          {SCREENSHOT_COLORS.map((item) => (
            <button
              key={item}
              type="button"
              title={item}
              aria-label={`颜色 ${item}`}
              aria-pressed={color === item}
              className="qw-shot-swatch"
              style={{ backgroundColor: item }}
              onClick={() => onSelectColor(item)}
            />
          ))}
        </div>

        <span className="qw-shot-sep" />

        <div className="qw-shot-widths">
          {SCREENSHOT_WIDTHS.map((item) => (
            <button
              key={item}
              type="button"
              title={`${item}px`}
              aria-label={`线宽 ${item}px`}
              aria-pressed={stroke === item}
              className="qw-shot-width"
              onClick={() => onSelectStroke(item)}
            >
              <span className="qw-shot-width-bar" style={{ height: item }} />
            </button>
          ))}
        </div>

        <span className="qw-shot-hint">Enter 复制 · Ctrl+S 保存 · Esc 取消</span>
      </div>
    </div>
  );
}
