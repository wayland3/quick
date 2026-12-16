/**
 * 截图选区与坐标换算的纯函数
 *
 * 坐标系约定：
 * - 选区/标注使用相对画面左上角的 CSS px
 * - 图像宽高来自后端，是物理像素
 * - 换算比例用「物理像素 / 实际渲染尺寸」，因此不依赖 devicePixelRatio
 */

export interface Point {
  x: number;
  y: number;
}

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Size {
  width: number;
  height: number;
}

export type ResizeHandle = 'nw' | 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w';

/** 选区最小尺寸（CSS px） */
export const MIN_SELECTION_SIZE = 8;

function clamp(value: number, min: number, max: number): number {
  if (max < min) return min;
  return Math.min(Math.max(value, min), max);
}

/** 任意方向拖拽 → 正矩形，并夹取到画面内 */
export function normalizeSelection(start: Point, end: Point, bounds: Size): Rect {
  const x1 = clamp(start.x, 0, bounds.width);
  const y1 = clamp(start.y, 0, bounds.height);
  const x2 = clamp(end.x, 0, bounds.width);
  const y2 = clamp(end.y, 0, bounds.height);
  return {
    x: Math.min(x1, x2),
    y: Math.min(y1, y2),
    width: Math.abs(x2 - x1),
    height: Math.abs(y2 - y1),
  };
}

/** 移动选区，整体夹取在画面内 */
export function moveSelection(selection: Rect, dx: number, dy: number, bounds: Size): Rect {
  return {
    ...selection,
    x: clamp(selection.x + dx, 0, Math.max(0, bounds.width - selection.width)),
    y: clamp(selection.y + dy, 0, Math.max(0, bounds.height - selection.height)),
  };
}

/** 拖动把手调整选区，保持最小尺寸并夹取到画面内 */
export function resizeSelection(
  selection: Rect,
  handle: ResizeHandle,
  dx: number,
  dy: number,
  bounds: Size,
  minSize = MIN_SELECTION_SIZE,
): Rect {
  let left = selection.x;
  let top = selection.y;
  let right = selection.x + selection.width;
  let bottom = selection.y + selection.height;

  if (handle.includes('w')) left = clamp(left + dx, 0, right - minSize);
  if (handle.includes('e')) right = clamp(right + dx, left + minSize, bounds.width);
  if (handle.includes('n')) top = clamp(top + dy, 0, bottom - minSize);
  if (handle.includes('s')) bottom = clamp(bottom + dy, top + minSize, bounds.height);

  return {
    x: left,
    y: top,
    width: Math.max(minSize, right - left),
    height: Math.max(minSize, bottom - top),
  };
}

export interface CropRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * CSS 选区 → 物理像素裁剪框
 *
 * 整数边界契约：start = round(x·scale)，end = round((x+w)·scale)，
 * 避免 1.5 倍缩放下选区两端各取整造成 ±1px 误差。
 */
export function toCropRect(
  selection: Rect,
  scaleX: number,
  scaleY: number,
  image: Size,
): CropRect {
  const startX = clamp(Math.round(selection.x * scaleX), 0, Math.max(0, image.width - 1));
  const startY = clamp(Math.round(selection.y * scaleY), 0, Math.max(0, image.height - 1));
  const endX = clamp(Math.round((selection.x + selection.width) * scaleX), startX + 1, image.width);
  const endY = clamp(
    Math.round((selection.y + selection.height) * scaleY),
    startY + 1,
    image.height,
  );

  return {
    x: startX,
    y: startY,
    width: endX - startX,
    height: endY - startY,
  };
}

/** 选区尺寸文案：CSS px × 物理像素 */
export function selectionLabel(selection: Rect, scaleX: number, scaleY: number): string {
  const width = Math.round(selection.width * scaleX);
  const height = Math.round(selection.height * scaleY);
  return `${Math.round(selection.width)} × ${Math.round(selection.height)}（${width} × ${height}）`;
}

/** 点是否在矩形内（边界算内） */
export function pointInRect(point: Point, rect: Rect): boolean {
  return (
    point.x >= rect.x &&
    point.x <= rect.x + rect.width &&
    point.y >= rect.y &&
    point.y <= rect.y + rect.height
  );
}

/** 工具栏位置：优先选区下方，放不下放上方，再不行放进选区底部 */
export function toolbarPosition(
  selection: Rect,
  viewport: Size,
  toolbar: Size,
  margin = 8,
): Point {
  const x = clamp(
    selection.x + selection.width / 2 - toolbar.width / 2,
    margin,
    Math.max(margin, viewport.width - toolbar.width - margin),
  );

  let y = selection.y + selection.height + margin;
  if (y + toolbar.height > viewport.height - margin) {
    y = selection.y - toolbar.height - margin;
  }
  if (y < margin) {
    y = selection.y + selection.height - toolbar.height - margin;
  }
  return {
    x,
    y: clamp(y, margin, Math.max(margin, viewport.height - toolbar.height - margin)),
  };
}

function pad(value: number, length = 2): string {
  return String(value).padStart(length, '0');
}

/** 默认文件名：Quick-YYYYMMDD-HHmmss.png */
export function defaultFileName(now: Date): string {
  return [
    'Quick-',
    now.getFullYear(),
    pad(now.getMonth() + 1),
    pad(now.getDate()),
    '-',
    pad(now.getHours()),
    pad(now.getMinutes()),
    pad(now.getSeconds()),
    '.png',
  ].join('');
}
