import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { save as saveDialog } from '@tauri-apps/plugin-dialog';
import { ipc } from '../lib/ipc';
import type { ScreenshotPayload } from '../lib/ipc';
import {
  MIN_SELECTION_SIZE,
  defaultFileName,
  isClickGesture,
  moveSelection,
  normalizeSelection,
  pointInRect,
  resizeSelection,
  seedHoverRect,
  selectionFromClick,
  selectionLabel,
  toCropRect,
  toViewportRect,
  toolbarPosition,
  windowAt,
} from '../lib/screenshot';
import type { Point, Rect, ResizeHandle, Size } from '../lib/screenshot';
import type { CropRect } from '../lib/screenshot';
import {
  DEFAULT_SCREENSHOT_COLOR,
  DEFAULT_SCREENSHOT_STROKE,
  DEFAULT_TOOLBAR_SIZE,
  ScreenshotToolbar,
} from '../components/ScreenshotToolbar';
import type { Tool } from '../components/ScreenshotToolbar';

interface ShapeBase {
  id: number;
  color: string;
  width: number;
}

type Shape =
  | (ShapeBase & { kind: 'rect'; rect: Rect })
  | (ShapeBase & { kind: 'ellipse'; rect: Rect })
  | (ShapeBase & { kind: 'arrow'; start: Point; end: Point })
  | (ShapeBase & { kind: 'pen'; points: Point[] })
  | (ShapeBase & { kind: 'text'; x: number; y: number; text: string; fontSize: number })
  | (ShapeBase & { kind: 'mosaic'; cells: Point[] });

type Drag =
  /** 按下但还没超过单击阈值：松开选窗口，拖动转框选 */
  | { kind: 'press'; start: Point }
  | { kind: 'new'; start: Point }
  | { kind: 'move'; start: Point; origin: Rect }
  | { kind: 'resize'; start: Point; origin: Rect; handle: ResizeHandle }
  | { kind: 'shape'; start: Point };

const MOSAIC_BLOCK = 12;
const TEXT_FONT_SIZE = 16;
/** 撤销栈上限（与产品文档一致） */
const MAX_UNDO = 50;

const TOOL_KEYS: Record<string, Tool> = {
  v: 'select',
  r: 'rect',
  e: 'ellipse',
  a: 'arrow',
  p: 'pen',
  t: 'text',
  m: 'mosaic',
};

const HANDLES: Array<{ id: ResizeHandle; x: number; y: number; cursor: string }> = [
  { id: 'nw', x: 0, y: 0, cursor: 'nwse-resize' },
  { id: 'n', x: 0.5, y: 0, cursor: 'ns-resize' },
  { id: 'ne', x: 1, y: 0, cursor: 'nesw-resize' },
  { id: 'e', x: 1, y: 0.5, cursor: 'ew-resize' },
  { id: 'se', x: 1, y: 1, cursor: 'nwse-resize' },
  { id: 's', x: 0.5, y: 1, cursor: 'ns-resize' },
  { id: 'sw', x: 0, y: 1, cursor: 'nesw-resize' },
  { id: 'w', x: 0, y: 0.5, cursor: 'ew-resize' },
];

let shapeId = 0;
function nextShapeId(): number {
  shapeId += 1;
  return shapeId;
}

function arrow(ctx: CanvasRenderingContext2D, start: Point, end: Point, width: number) {
  const angle = Math.atan2(end.y - start.y, end.x - start.x);
  const head = Math.max(10, width * 3);
  ctx.beginPath();
  ctx.moveTo(end.x - head * Math.cos(angle - Math.PI / 6), end.y - head * Math.sin(angle - Math.PI / 6));
  ctx.lineTo(end.x, end.y);
  ctx.lineTo(end.x - head * Math.cos(angle + Math.PI / 6), end.y - head * Math.sin(angle + Math.PI / 6));
  ctx.stroke();
}

/** 预览与导出共用：在 CSS 坐标下绘制标注 */
function renderShapes(
  ctx: CanvasRenderingContext2D,
  shapes: Shape[],
  draft: Shape | null,
  getMosaicSource: () => HTMLCanvasElement | null,
) {
  const all = draft ? [...shapes, draft] : shapes;
  if (all.length === 0) return;

  for (const shape of all) {
    ctx.strokeStyle = shape.color;
    ctx.fillStyle = shape.color;
    ctx.lineWidth = shape.width;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';

    switch (shape.kind) {
      case 'rect':
        ctx.strokeRect(shape.rect.x, shape.rect.y, shape.rect.width, shape.rect.height);
        break;
      case 'ellipse': {
        const cx = shape.rect.x + shape.rect.width / 2;
        const cy = shape.rect.y + shape.rect.height / 2;
        ctx.beginPath();
        ctx.ellipse(cx, cy, shape.rect.width / 2, shape.rect.height / 2, 0, 0, Math.PI * 2);
        ctx.stroke();
        break;
      }
      case 'arrow':
        ctx.beginPath();
        ctx.moveTo(shape.start.x, shape.start.y);
        ctx.lineTo(shape.end.x, shape.end.y);
        ctx.stroke();
        arrow(ctx, shape.start, shape.end, shape.width);
        break;
      case 'pen':
        if (shape.points.length > 1) {
          const first = shape.points[0];
          if (!first) break;
          ctx.beginPath();
          ctx.moveTo(first.x, first.y);
          for (const point of shape.points.slice(1)) {
            ctx.lineTo(point.x, point.y);
          }
          ctx.stroke();
        }
        break;
      case 'text': {
        ctx.font = `${shape.fontSize}px system-ui, -apple-system, "Segoe UI", sans-serif`;
        ctx.textBaseline = 'top';
        shape.text.split('\n').forEach((line, index) => {
          ctx.fillText(line, shape.x, shape.y + index * shape.fontSize * 1.3);
        });
        break;
      }
      case 'mosaic': {
        const source = getMosaicSource();
        if (!source) break;
        ctx.imageSmoothingEnabled = false;
        for (const cell of shape.cells) {
          ctx.drawImage(
            source,
            cell.x / MOSAIC_BLOCK,
            cell.y / MOSAIC_BLOCK,
            1,
            1,
            cell.x,
            cell.y,
            MOSAIC_BLOCK,
            MOSAIC_BLOCK,
          );
        }
        break;
      }
    }
  }
}

function createShape(tool: Tool, start: Point, color: string, width: number): Shape | null {
  switch (tool) {
    case 'rect':
      return { id: nextShapeId(), kind: 'rect', rect: { x: start.x, y: start.y, width: 0, height: 0 }, color, width };
    case 'ellipse':
      return {
        id: nextShapeId(),
        kind: 'ellipse',
        rect: { x: start.x, y: start.y, width: 0, height: 0 },
        color,
        width,
      };
    case 'arrow':
      return { id: nextShapeId(), kind: 'arrow', start, end: start, color, width };
    case 'pen':
      return { id: nextShapeId(), kind: 'pen', points: [start], color, width };
    case 'mosaic':
      return {
        id: nextShapeId(),
        kind: 'mosaic',
        cells: [snapCell(start)],
        color,
        width,
      };
    default:
      return null;
  }
}

function snapCell(point: Point): Point {
  return {
    x: Math.floor(point.x / MOSAIC_BLOCK) * MOSAIC_BLOCK,
    y: Math.floor(point.y / MOSAIC_BLOCK) * MOSAIC_BLOCK,
  };
}

function updateDraftShape(draft: Shape, start: Point, point: Point, viewport: Size): Shape {
  switch (draft.kind) {
    case 'rect':
    case 'ellipse':
      return { ...draft, rect: normalizeSelection(start, point, viewport) };
    case 'arrow':
      return { ...draft, end: point };
    case 'pen': {
      const last = draft.points[draft.points.length - 1];
      if (last && Math.hypot(point.x - last.x, point.y - last.y) < 2) return draft;
      return { ...draft, points: [...draft.points, point] };
    }
    case 'mosaic': {
      const cell = snapCell(point);
      if (draft.cells.some((item) => item.x === cell.x && item.y === cell.y)) return draft;
      return { ...draft, cells: [...draft.cells, cell] };
    }
    default:
      return draft;
  }
}

/** 追加标注并裁剪撤销栈上限 */
function withShape(list: Shape[], shape: Shape): Shape[] {
  const next = [...list, shape];
  return next.length > MAX_UNDO ? next.slice(next.length - MAX_UNDO) : next;
}

function isMeaningfulShape(shape: Shape): boolean {
  switch (shape.kind) {
    case 'rect':
    case 'ellipse':
      return shape.rect.width >= 2 && shape.rect.height >= 2;
    case 'arrow':
      return Math.hypot(shape.end.x - shape.start.x, shape.end.y - shape.start.y) >= 4;
    case 'pen':
      return shape.points.length > 1;
    case 'mosaic':
      return shape.cells.length > 0;
    case 'text':
      return shape.text.trim().length > 0;
  }
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : '操作失败，请稍后重试';
}

/** 截图时间点的窗口矩形（物理像素）→ 视口 CSS px */
function hoverWindowsInViewport(
  payload: ScreenshotPayload,
  width: number,
  height: number,
): Rect[] {
  const scaleX = payload.width / Math.max(1, width);
  const scaleY = payload.height / Math.max(1, height);
  return payload.windows.map((rect) => toViewportRect(rect, scaleX, scaleY));
}

export function ScreenshotOverlay() {
  const [shot, setShot] = useState<ScreenshotPayload | null>(null);
  const [src, setSrc] = useState('');
  const [error, setError] = useState('');
  const [toast, setToast] = useState('');
  const [selection, setSelection] = useState<Rect | null>(null);
  const [tool, setTool] = useState<Tool>('select');
  const [color, setColor] = useState<string>(DEFAULT_SCREENSHOT_COLOR);
  const [stroke, setStroke] = useState<number>(DEFAULT_SCREENSHOT_STROKE);
  const [shapes, setShapes] = useState<Shape[]>([]);
  const [redoStack, setRedoStack] = useState<Shape[]>([]);
  const [draft, setDraft] = useState<Shape | null>(null);
  const [textDraft, setTextDraft] = useState<{ x: number; y: number; value: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [hover, setHover] = useState<Rect | null>(null);
  const [toolbarSize, setToolbarSize] = useState<Size>(DEFAULT_TOOLBAR_SIZE);
  const [viewport, setViewport] = useState<Size>(() => ({
    width: window.innerWidth,
    height: window.innerHeight,
  }));

  const shotIdRef = useRef(0);
  const imgRef = useRef<HTMLImageElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const dragRef = useRef<Drag | null>(null);
  const draftRef = useRef<Shape | null>(null);
  const shapesRef = useRef<Shape[]>([]);
  const selectionRef = useRef<Rect | null>(null);
  const shotRef = useRef<ScreenshotPayload | null>(null);
  const hoverRef = useRef<Rect | null>(null);
  const hoverWindowsRef = useRef<Rect[]>([]);
  /** 光标相对整图的 0..1 比例：视口尺寸变化后仍能换算回正确位置 */
  const cursorRef = useRef<Point | null>(null);
  /** 用户是否真的移动过鼠标；移动过就不再覆盖他选中的悬停目标 */
  const pointerMovedRef = useRef(false);
  const busyRef = useRef(false);
  /** 本次手势是否从已有选区内部按下：双击复制只在这种情况下生效 */
  const selectionGestureRef = useRef<'new' | 'existing'>('new');
  // 马赛克缩小图按「截图 + 视口尺寸」缓存，涂抹时不再每帧重算
  const mosaicCacheRef = useRef<{ key: string; canvas: HTMLCanvasElement } | null>(null);

  useEffect(() => {
    shapesRef.current = shapes;
  }, [shapes]);
  useEffect(() => {
    selectionRef.current = selection;
  }, [selection]);
  useEffect(() => {
    shotRef.current = shot;
  }, [shot]);
  useEffect(() => {
    busyRef.current = busy;
  }, [busy]);

  /** 马赛克底图：整图缩到 1/块大小，按截图与视口缓存 */
  const getMosaicSource = useCallback((): HTMLCanvasElement | null => {
    const img = imgRef.current;
    if (!img) return null;
    const key = `${src}|${Math.round(viewport.width)}x${Math.round(viewport.height)}`;
    if (mosaicCacheRef.current?.key === key) return mosaicCacheRef.current.canvas;
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.ceil(viewport.width / MOSAIC_BLOCK));
    canvas.height = Math.max(1, Math.ceil(viewport.height / MOSAIC_BLOCK));
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    mosaicCacheRef.current = { key, canvas };
    return canvas;
  }, [src, viewport.width, viewport.height]);

  const busyTimerRef = useRef<number | null>(null);

  // 任何 IPC 卡住都不该让截图窗口失去 Esc：超时兜底解除 busy
  const beginBusy = useCallback(() => {
    if (busyTimerRef.current !== null) window.clearTimeout(busyTimerRef.current);
    busyRef.current = true;
    setBusy(true);
    busyTimerRef.current = window.setTimeout(() => {
      busyTimerRef.current = null;
      busyRef.current = false;
      setBusy(false);
    }, 30000);
  }, []);

  const endBusy = useCallback(() => {
    if (busyTimerRef.current !== null) {
      window.clearTimeout(busyTimerRef.current);
      busyTimerRef.current = null;
    }
    busyRef.current = false;
    setBusy(false);
  }, []);

  useEffect(
    () => () => {
      if (busyTimerRef.current !== null) window.clearTimeout(busyTimerRef.current);
    },
    [],
  );

  const setDraftShape = useCallback((next: Shape | null) => {
    draftRef.current = next;
    setDraft(next);
  }, []);

  /** 悬停高亮去重：同一窗口内移动不触发重绘 */
  const setHoverRect = useCallback((next: Rect | null) => {
    const prev = hoverRef.current;
    if (prev === next) return;
    if (
      prev &&
      next &&
      prev.x === next.x &&
      prev.y === next.y &&
      prev.width === next.width &&
      prev.height === next.height
    ) {
      return;
    }
    hoverRef.current = next;
    setHover(next);
  }, []);

  /** 命中光标下的窗口；桌面空白回退整个显示器 */
  const hoverAt = useCallback(
    (point: Point): Rect =>
      windowAt(point, hoverWindowsRef.current) ?? {
        x: 0,
        y: 0,
        width: viewport.width,
        height: viewport.height,
      },
    [viewport.width, viewport.height],
  );

  /**
   * 按给定视口重算窗口矩形，并用光标比例重新播种悬停
   *
   * 光标存的是相对整图的比例，因此 640×480 → 全屏这类视口变化后仍能换算回
   * 正确位置；窗口显示后调用它就能修正第一帧按旧尺寸算出的高亮。
   */
  const seedHover = useCallback(
    (payload: ScreenshotPayload, width: number, height: number) => {
      const safeWidth = Math.max(1, width);
      const safeHeight = Math.max(1, height);
      const windows = hoverWindowsInViewport(payload, safeWidth, safeHeight);
      hoverWindowsRef.current = windows;
      const cursor = cursorRef.current;
      setHoverRect(
        seedHoverRect(
          cursor ? { x: cursor.x * safeWidth, y: cursor.y * safeHeight } : null,
          windows,
          { width: safeWidth, height: safeHeight },
        ),
      );
    },
    [setHoverRect],
  );

  const resetInteraction = useCallback(() => {
    setSelection(null);
    selectionRef.current = null;
    setShapes([]);
    setRedoStack([]);
    setDraftShape(null);
    setTextDraft(null);
    setTool('select');
    setError('');
    setHoverRect(null);
  }, [setDraftShape, setHoverRect]);

  const handleToolbarSize = useCallback((size: Size) => {
    setToolbarSize((prev) =>
      prev.width === size.width && prev.height === size.height ? prev : size,
    );
  }, []);

  // 加载当前截图：事件可能早于监听器，挂载后主动拉一次
  useEffect(() => {
    let disposed = false;

    const apply = (payload: ScreenshotPayload | null) => {
      if (disposed || !payload) return;
      if (shotIdRef.current === payload.shot_id) return;
      shotIdRef.current = payload.shot_id;
      setShot(payload);
      setSrc(`data:image/png;base64,${payload.png_base64}`);

      // 光标按整图比例保存：后续视口变化（首帧全屏、缩放）仍能换算回正确位置
      cursorRef.current = payload.cursor
        ? {
            x: payload.cursor.x / Math.max(1, payload.width),
            y: payload.cursor.y / Math.max(1, payload.height),
          }
        : null;
      pointerMovedRef.current = false;
      resetInteraction();

      // 首次创建窗口时 WebView 可能还在 640×480 布局里；先用当前视口播种，
      // 等 ResizeObserver/resize 把真实视口写进 state 后再由 effect 重新播种。
      // 隐藏窗口可能报 0 尺寸，这时留给视口 effect 播种，避免算出 1px 的假整屏。
      if (window.innerWidth > 0 && window.innerHeight > 0) {
        seedHover(payload, window.innerWidth, window.innerHeight);
      }
    };

    ipc.screenshotPayload(0).then(apply).catch((reason) => setError(errorMessage(reason)));

    const unlisten = listen<{ shot_id?: number }>('screenshot://armed', (event) => {
      const id = event.payload?.shot_id;
      if (!id) return;
      ipc
        .screenshotPayload(id)
        .then(apply)
        .catch((reason) => setError(errorMessage(reason)));
    });

    return () => {
      disposed = true;
      unlisten.then((fn) => fn());
    };
  }, [resetInteraction, seedHover]);

  // 视口监听：ResizeObserver 兜底「首次创建时全屏 resize 早于 window resize 监听器」
  // 的情况，保证 state 里最终是真实渲染尺寸
  useEffect(() => {
    const element = rootRef.current;
    const update = () => {
      const width = element?.clientWidth || window.innerWidth;
      const height = element?.clientHeight || window.innerHeight;
      // 隐藏 / 尚未布局时保留旧值，等真实尺寸出现再更新
      if (!width || !height) return;
      setViewport((prev) =>
        prev.width === width && prev.height === height ? prev : { width, height },
      );
    };
    update();
    window.addEventListener('resize', update);
    let observer: ResizeObserver | null = null;
    if (element && typeof ResizeObserver !== 'undefined') {
      observer = new ResizeObserver(update);
      observer.observe(element);
    }
    return () => {
      window.removeEventListener('resize', update);
      observer?.disconnect();
    };
  }, []);

  // 视口 / 截图变化时重算窗口矩形；还没选区、鼠标也没动过时重新播种悬停，
  // 让首帧就显示光标所在窗口，而不是先整屏再被鼠标修正
  useEffect(() => {
    const currentShot = shotRef.current;
    if (!currentShot) return;
    // 隐藏 / 尚未布局时不播种：等 ResizeObserver 给出真实尺寸，避免 1px 假整屏
    if (viewport.width <= 0 || viewport.height <= 0) return;
    const width = viewport.width;
    const height = viewport.height;
    hoverWindowsRef.current = hoverWindowsInViewport(currentShot, width, height);
    if (!selectionRef.current && !pointerMovedRef.current) {
      seedHover(currentShot, width, height);
    }
  }, [shot, viewport.width, viewport.height, seedHover]);

  // 图像解码完成后再让后端显示窗口
  useEffect(() => {
    if (!src || !shot) return;
    const img = imgRef.current;
    if (!img) return;
    let disposed = false;
    let sent = false;
    let timer: number | null = null;
    const send = () => {
      if (sent || disposed) return;
      sent = true;
      if (timer !== null) {
        window.clearTimeout(timer);
        timer = null;
      }
      ipc.screenshotUiReady(shot.shot_id).catch(() => undefined);
    };
    const ready = () => {
      if (disposed) return;
      // 等一帧再显示：确保新图 + 悬停高亮已经合成。隐藏窗口的 rAF 可能被
      // 节流，用 32ms 超时兜底，避免后端一直等到超时才显示。
      timer = window.setTimeout(send, 32);
      window.requestAnimationFrame(send);
    };
    if (typeof img.decode === 'function') {
      img.decode().then(ready).catch(ready);
    } else {
      ready();
    }
    return () => {
      disposed = true;
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [src, shot]);

  // 标注层重绘
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ratio = window.devicePixelRatio || 1;
    canvas.width = Math.max(1, Math.round(viewport.width * ratio));
    canvas.height = Math.max(1, Math.round(viewport.height * ratio));
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, viewport.width, viewport.height);
    const current = selectionRef.current;
    if (!current) return;
    ctx.save();
    ctx.beginPath();
    ctx.rect(current.x, current.y, current.width, current.height);
    ctx.clip();
    renderShapes(ctx, shapes, draft, getMosaicSource);
    ctx.restore();
  }, [shapes, draft, selection, viewport, src, getMosaicSource]);

  useEffect(() => {
    if (!toast) return;
    const timer = window.setTimeout(() => setToast(''), 3000);
    return () => window.clearTimeout(timer);
  }, [toast]);

  const cancel = useCallback(() => {
    // 复制/保存进行中不改状态：否则会出现「窗口关了但剪贴板已写入」
    if (busyRef.current) return;
    const id = shotIdRef.current;
    if (!id) return;
    ipc.screenshotCancel(id).catch((reason) => setToast(errorMessage(reason)));
  }, []);

  const exportPng = useCallback((): { png: string; crop: CropRect } | null => {
    const currentShot = shotRef.current;
    const currentSelection = selectionRef.current;
    const img = imgRef.current;
    if (!currentShot || !currentSelection || !img) return null;

    // 用实际渲染尺寸换算，而不是 viewport state：后者可能比布局慢一帧
    const renderWidth = img.clientWidth > 0 ? img.clientWidth : viewport.width;
    const renderHeight = img.clientHeight > 0 ? img.clientHeight : viewport.height;
    const scaleX = currentShot.width / renderWidth;
    const scaleY = currentShot.height / renderHeight;
    const crop = toCropRect(currentSelection, scaleX, scaleY, {
      width: currentShot.width,
      height: currentShot.height,
    });

    const canvas = document.createElement('canvas');
    canvas.width = crop.width;
    canvas.height = crop.height;
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;

    ctx.drawImage(
      img,
      crop.x,
      crop.y,
      crop.width,
      crop.height,
      0,
      0,
      crop.width,
      crop.height,
    );

    ctx.save();
    ctx.translate(-crop.x, -crop.y);
    ctx.scale(scaleX, scaleY);
    renderShapes(ctx, shapesRef.current, null, getMosaicSource);
    ctx.restore();

    const dataUrl = canvas.toDataURL('image/png');
    const png = dataUrl.split(',')[1];
    return png ? { png, crop } : null;
  }, [viewport, getMosaicSource]);

  const copy = useCallback(async () => {
    if (busyRef.current) return;
    const id = shotIdRef.current;
    const exported = exportPng();
    if (!id || !exported) {
      setToast('请先框选区域');
      return;
    }
    beginBusy();
    try {
      await ipc.screenshotCopy(id, exported.png);
    } catch (reason) {
      setToast(errorMessage(reason));
    } finally {
      endBusy();
    }
  }, [beginBusy, endBusy, exportPng]);

  const save = useCallback(async () => {
    if (busyRef.current) return;
    const id = shotIdRef.current;
    const exported = exportPng();
    if (!id || !exported) {
      setToast('请先框选区域');
      return;
    }
    beginBusy();
    // 原生存档对话框不是置顶窗口：暂停失焦取消，并让后端临时取消截图窗口置顶
    await ipc.screenshotSetModal(true).catch(() => undefined);
    let saved = false;
    try {
      const picked = await saveDialog({
        defaultPath: defaultFileName(new Date()),
        filters: [{ name: 'PNG 图片', extensions: ['png'] }],
      });
      if (picked) {
        const target = /\.[^./\\]+$/.test(picked) ? picked : `${picked}.png`;
        await ipc.screenshotSave(id, exported.png, target);
        // 成功后截图窗口已由后端关闭，不再恢复对话框模式
        saved = true;
      }
    } catch (reason) {
      setToast(errorMessage(reason));
    } finally {
      if (!saved) {
        await ipc.screenshotSetModal(false).catch(() => undefined);
      }
      endBusy();
    }
  }, [beginBusy, endBusy, exportPng]);

  /** 把当前选区贴到桌面：建贴图窗口后关闭截图窗口 */
  const pin = useCallback(async () => {
    if (busyRef.current) return;
    const id = shotIdRef.current;
    const exported = exportPng();
    if (!id || !exported) {
      setToast('请先框选区域');
      return;
    }
    beginBusy();
    try {
      const { x, y, width, height } = exported.crop;
      await ipc.pinCreate(id, exported.png, x, y, width, height);
      await ipc.screenshotCancel(id);
    } catch (reason) {
      setToast(errorMessage(reason));
    } finally {
      endBusy();
    }
  }, [beginBusy, endBusy, exportPng]);

  const undo = useCallback(() => {
    const current = shapesRef.current;
    if (current.length === 0) return;
    const last = current[current.length - 1];
    if (!last) return;
    const next = current.slice(0, -1);
    shapesRef.current = next;
    setShapes(next);
    setRedoStack((stack) => [...stack, last].slice(-MAX_UNDO));
  }, []);

  const redo = useCallback(() => {
    const last = redoStack[redoStack.length - 1];
    if (!last) return;
    const nextShapes = withShape(shapesRef.current, last);
    shapesRef.current = nextShapes;
    setShapes(nextShapes);
    setRedoStack(redoStack.slice(0, -1));
  }, [redoStack]);

  const commitText = useCallback(() => {
    const draftText = textDraft;
    if (!draftText) return;
    const text = draftText.value.trim();
    if (text) {
      const shape: Shape = {
        id: nextShapeId(),
        kind: 'text',
        x: draftText.x,
        y: draftText.y,
        text: draftText.value,
        color,
        width: stroke,
        fontSize: TEXT_FONT_SIZE,
      };
      const next = withShape(shapesRef.current, shape);
      shapesRef.current = next;
      setShapes(next);
      setRedoStack([]);
    }
    setTextDraft(null);
  }, [textDraft, color, stroke]);

  // 键盘
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      if (textDraft) return;

      const mod = event.ctrlKey || event.metaKey;
      if (event.key === 'Escape') {
        event.preventDefault();
        cancel();
        return;
      }
      if (event.key === 'Enter' || (mod && event.key.toLowerCase() === 'c')) {
        event.preventDefault();
        void copy();
        return;
      }
      if (mod && event.key.toLowerCase() === 's') {
        event.preventDefault();
        void save();
        return;
      }
      if (mod && event.key.toLowerCase() === 'z') {
        event.preventDefault();
        if (event.shiftKey) redo();
        else undo();
        return;
      }
      if (mod && event.key.toLowerCase() === 'y') {
        event.preventDefault();
        redo();
        return;
      }
      const mapped = TOOL_KEYS[event.key.toLowerCase()];
      if (mapped && !mod && !event.altKey) {
        event.preventDefault();
        setTool(mapped);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [cancel, copy, redo, save, undo, textDraft]);

  const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    const point = { x: event.clientX, y: event.clientY };

    if (!selection || tool === 'select') {
      if (selection && pointInRect(point, selection)) {
        // 已开始标注：选区锁定，避免标注与选区错位
        if (shapesRef.current.length > 0 || textDraft) return;
        selectionGestureRef.current = 'existing';
        dragRef.current = { kind: 'move', start: point, origin: selection };
        event.currentTarget.setPointerCapture(event.pointerId);
        setDragging(true);
        return;
      }

      // 未选中 / 点击选区外：先按单击处理，位移超过阈值再升级为框选
      const nextShapes: Shape[] = [];
      shapesRef.current = nextShapes;
      setShapes(nextShapes);
      setRedoStack([]);
      setDraftShape(null);
      setTextDraft(null);
      selectionRef.current = null;
      setSelection(null);
      selectionGestureRef.current = 'new';
      setHoverRect(hoverAt(point));
      dragRef.current = { kind: 'press', start: point };
      event.currentTarget.setPointerCapture(event.pointerId);
      return;
    }

    if (!selection || !pointInRect(point, selection)) return;

    selectionGestureRef.current = 'existing';

    if (tool === 'text') {
      setTextDraft({ x: point.x, y: point.y, value: '' });
      return;
    }

    const shape = createShape(tool, point, color, stroke);
    if (!shape) return;
    dragRef.current = { kind: 'shape', start: point };
    setDraftShape(shape);
    setDragging(true);
    event.currentTarget.setPointerCapture(event.pointerId);
  };

  const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const point = { x: event.clientX, y: event.clientY };
    pointerMovedRef.current = true;
    const drag = dragRef.current;

    if (!drag) {
      // 未选区时高亮光标下的窗口（同一窗口内移动由 setHoverRect 去重）
      if (!selectionRef.current) setHoverRect(hoverAt(point));
      return;
    }

    if (drag.kind === 'press') {
      if (isClickGesture(drag.start, point)) {
        setHoverRect(hoverAt(point));
        return;
      }
      setHoverRect(null);
      const rect = normalizeSelection(drag.start, point, viewport);
      selectionRef.current = rect;
      setSelection(rect);
      dragRef.current = { kind: 'new', start: drag.start };
      setDragging(true);
      return;
    }

    if (drag.kind === 'new') {
      const rect = normalizeSelection(drag.start, point, viewport);
      selectionRef.current = rect;
      setSelection(rect);
      return;
    }
    if (drag.kind === 'move') {
      const rect = moveSelection(drag.origin, point.x - drag.start.x, point.y - drag.start.y, viewport);
      selectionRef.current = rect;
      setSelection(rect);
      return;
    }
    if (drag.kind === 'resize') {
      const rect = resizeSelection(
        drag.origin,
        drag.handle,
        point.x - drag.start.x,
        point.y - drag.start.y,
        viewport,
      );
      selectionRef.current = rect;
      setSelection(rect);
      return;
    }
    if (drag.kind === 'shape' && draftRef.current) {
      setDraftShape(updateDraftShape(draftRef.current, drag.start, point, viewport));
    }
  };

  const onPointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    dragRef.current = null;
    setDragging(false);
    if (!drag) return;
    const point = { x: event.clientX, y: event.clientY };

    if (drag.kind === 'press') {
      const rect = selectionFromClick(point, hoverWindowsRef.current, viewport);
      selectionRef.current = rect;
      setSelection(rect);
      setHoverRect(null);
      return;
    }

    if (drag.kind === 'new') {
      const rect = normalizeSelection(drag.start, point, viewport);
      if (rect.width < MIN_SELECTION_SIZE || rect.height < MIN_SELECTION_SIZE) {
        // 4–8px 的抖动按单击处理，避免「点了但什么都没发生」
        const fallback = selectionFromClick(drag.start, hoverWindowsRef.current, viewport);
        selectionRef.current = fallback;
        setSelection(fallback);
        setHoverRect(null);
      } else {
        selectionRef.current = rect;
        setSelection(rect);
      }
      return;
    }

    if (drag.kind === 'shape') {
      const shape = draftRef.current;
      if (shape && isMeaningfulShape(shape)) {
        const next = withShape(shapesRef.current, shape);
        shapesRef.current = next;
        setShapes(next);
        setRedoStack([]);
      }
      setDraftShape(null);
    }
  };

  const startResize = (event: React.PointerEvent<HTMLDivElement>, handle: ResizeHandle) => {
    if (!selection) return;
    event.stopPropagation();
    event.preventDefault();
    dragRef.current = {
      kind: 'resize',
      start: { x: event.clientX, y: event.clientY },
      origin: selection,
      handle,
    };
    event.currentTarget.setPointerCapture(event.pointerId);
    setDragging(true);
  };

  const onPointerCancel = () => {
    dragRef.current = null;
    setDraftShape(null);
    setDragging(false);
    if (!selectionRef.current) setHoverRect(null);
  };

  const locked = shapes.length > 0 || textDraft !== null;
  const toolbar = selection ? toolbarPosition(selection, viewport, toolbarSize) : null;
  const scaleX = shot ? shot.width / (imgRef.current?.clientWidth || viewport.width) : 1;
  const scaleY = shot ? shot.height / (imgRef.current?.clientHeight || viewport.height) : 1;
  const hoverIsFullMonitor =
    !!hover && hover.x <= 0 && hover.y <= 0 &&
    hover.width >= viewport.width && hover.height >= viewport.height;
  const hoverLabelLeft = hover
    ? Math.min(Math.max(hover.x, 8), Math.max(8, viewport.width - 200))
    : 0;
  const hoverLabelTop = hover
    ? hover.y >= 24
      ? hover.y - 24
      : Math.min(hover.y + 8, Math.max(8, viewport.height - 24))
    : 0;

  return (
    <div
      ref={rootRef}
      className="relative h-screen w-screen select-none overflow-hidden bg-black"
      style={{ cursor: selection ? (tool === 'select' ? 'default' : 'crosshair') : 'crosshair' }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerCancel}
      onDoubleClick={() => {
        // 只有「按下时选区已存在」的两次点击才复制：
        // 快速点 A 再点 B（重选）不应静默写剪贴板
        if (selectionRef.current && !textDraft && selectionGestureRef.current === 'existing') {
          void copy();
        }
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        if (busyRef.current) return;
        if (textDraft) setTextDraft(null);
        else cancel();
      }}
    >
      {src ? (
        <img
          ref={imgRef}
          src={src}
          alt=""
          draggable={false}
          className="pointer-events-none absolute inset-0 h-full w-full"
        />
      ) : null}

      {!selection && hover ? (
        <>
          {!hoverIsFullMonitor ? (
            <div
              className="pointer-events-none absolute border border-white/90"
              style={{
                left: hover.x,
                top: hover.y,
                width: hover.width,
                height: hover.height,
                boxShadow: '0 0 0 9999px rgba(0, 0, 0, 0.45)',
              }}
            />
          ) : null}
          <div
            className="pointer-events-none absolute rounded-sm bg-black/70 px-2 py-1 text-[11px] text-white"
            style={{
              left: hoverLabelLeft,
              top: hoverLabelTop,
              fontVariantNumeric: 'tabular-nums',
            }}
          >
            {hoverIsFullMonitor ? '整个显示器' : selectionLabel(hover, scaleX, scaleY)}
            <span className="ml-1 text-white/55">单击选择</span>
          </div>
        </>
      ) : null}

      {!selection && !hover ? (
        <div className="pointer-events-none absolute inset-0 bg-black/30" />
      ) : null}

      {selection ? (
        <>
          <div
            className="pointer-events-none absolute border border-white/90"
            style={{
              left: selection.x,
              top: selection.y,
              width: selection.width,
              height: selection.height,
              boxShadow: '0 0 0 9999px rgba(0, 0, 0, 0.45)',
            }}
          />
          {selection.width > 0 && selection.height > 0 ? (
            <div
              className="pointer-events-none absolute rounded-sm bg-black/60 px-1.5 py-0.5 text-[11px] text-white"
              style={{
                left: selection.x,
                top: Math.max(0, selection.y - 22),
                fontVariantNumeric: 'tabular-nums',
              }}
            >
              {selectionLabel(selection, scaleX, scaleY)}
            </div>
          ) : null}
        </>
      ) : null}

      <canvas ref={canvasRef} className="pointer-events-none absolute inset-0" style={{ width: viewport.width, height: viewport.height }} />

      {selection && !locked && !dragging
        ? HANDLES.map((handle) => (
            <div
              key={handle.id}
              className="absolute z-10 h-2.5 w-2.5 -translate-x-1/2 -translate-y-1/2 rounded-sm border border-black/50 bg-white"
              style={{
                left: selection.x + selection.width * handle.x,
                top: selection.y + selection.height * handle.y,
                cursor: handle.cursor,
              }}
              onPointerDown={(event) => startResize(event, handle.id)}
            />
          ))
        : null}

      {textDraft ? (
        <textarea
          autoFocus
          value={textDraft.value}
          onChange={(event) => setTextDraft({ ...textDraft, value: event.target.value })}
          onPointerDown={(event) => event.stopPropagation()}
          onKeyDown={(event) => {
            event.stopPropagation();
            if (event.key === 'Escape') {
              event.preventDefault();
              setTextDraft(null);
            } else if (event.key === 'Enter' && !event.shiftKey) {
              event.preventDefault();
              commitText();
            }
          }}
          className="absolute z-30 min-h-[28px] w-[220px] resize-none rounded border border-white/60 bg-black/70 p-1 text-sm text-white outline-none"
          style={{ left: textDraft.x, top: textDraft.y }}
          placeholder="输入文字，Enter 完成"
        />
      ) : null}

      {selection && toolbar && !dragging ? (
        <div className="absolute z-20" style={{ left: toolbar.x, top: toolbar.y }}>
          <ScreenshotToolbar
            tool={tool}
            color={color}
            stroke={stroke}
            busy={busy}
            canUndo={shapes.length > 0}
            canRedo={redoStack.length > 0}
            onSelectTool={setTool}
            onSelectColor={setColor}
            onSelectStroke={setStroke}
            onUndo={undo}
            onRedo={redo}
            onPin={() => void pin()}
            onSave={() => void save()}
            onCopy={() => void copy()}
            onCancel={cancel}
            onSize={handleToolbarSize}
          />
        </div>
      ) : null}

      {!selection ? (
        <div className="pointer-events-none absolute left-1/2 top-6 -translate-x-1/2 rounded bg-black/60 px-3 py-1 text-xs text-white">
          移动高亮窗口 · 单击选中 · 拖拽框选 · Esc 取消
        </div>
      ) : null}

      {error ? (
        <div className="absolute left-1/2 top-1/2 z-40 -translate-x-1/2 -translate-y-1/2 rounded-md bg-[var(--surface)] px-4 py-3 text-sm text-[var(--danger)] shadow-lg">
          {error}
          <button type="button" onClick={cancel} className="ml-3 text-xs text-[var(--text-muted)] underline">
            关闭
          </button>
        </div>
      ) : null}

      {toast ? (
        <div className="absolute bottom-6 left-1/2 z-40 -translate-x-1/2 rounded bg-black/75 px-3 py-1.5 text-xs text-white">
          {toast}
        </div>
      ) : null}
    </div>
  );
}
