import { describe, expect, it } from 'vitest';
import {
  defaultFileName,
  moveSelection,
  normalizeSelection,
  pointInRect,
  resizeSelection,
  selectionLabel,
  toCropRect,
  toolbarPosition,
} from './screenshot';

const bounds = { width: 1920, height: 1080 };

describe('截图选区', () => {
  it('反向拖拽归一化为正矩形', () => {
    expect(normalizeSelection({ x: 300, y: 200 }, { x: 100, y: 50 }, bounds)).toEqual({
      x: 100,
      y: 50,
      width: 200,
      height: 150,
    });
  });

  it('拖出画面时夹取到边界', () => {
    expect(normalizeSelection({ x: -20, y: 1000 }, { x: 2000, y: 1200 }, bounds)).toEqual({
      x: 0,
      y: 1000,
      width: 1920,
      height: 80,
    });
  });

  it('移动选区时整体夹取', () => {
    const selection = { x: 10, y: 10, width: 100, height: 100 };
    expect(moveSelection(selection, -50, -50, bounds)).toEqual({
      x: 0,
      y: 0,
      width: 100,
      height: 100,
    });
    expect(moveSelection(selection, 5000, 5000, bounds)).toEqual({
      x: 1820,
      y: 980,
      width: 100,
      height: 100,
    });
  });

  it('缩放保持最小尺寸', () => {
    const selection = { x: 100, y: 100, width: 100, height: 100 };
    expect(resizeSelection(selection, 'e', -500, 0, bounds)).toEqual({
      x: 100,
      y: 100,
      width: 8,
      height: 100,
    });
    expect(resizeSelection(selection, 'nw', 500, 500, bounds)).toEqual({
      x: 192,
      y: 192,
      width: 8,
      height: 8,
    });
  });

  it('缩放不超出画面', () => {
    const selection = { x: 1800, y: 1000, width: 100, height: 80 };
    expect(resizeSelection(selection, 'se', 500, 500, bounds)).toEqual({
      x: 1800,
      y: 1000,
      width: 120,
      height: 80,
    });
  });

  it('点是否在选区内（边界算内）', () => {
    const selection = { x: 10, y: 10, width: 100, height: 50 };
    expect(pointInRect({ x: 10, y: 10 }, selection)).toBe(true);
    expect(pointInRect({ x: 110, y: 60 }, selection)).toBe(true);
    expect(pointInRect({ x: 111, y: 60 }, selection)).toBe(false);
  });
});

describe('裁剪换算', () => {
  const image = { width: 3840, height: 2160 };

  it('scale = 1 时按 CSS 像素直接裁剪', () => {
    expect(toCropRect({ x: 100, y: 50, width: 200, height: 100 }, 1, 1, image)).toEqual({
      x: 100,
      y: 50,
      width: 200,
      height: 100,
    });
  });

  it('scale = 1.5 时两端分别取整', () => {
    expect(
      toCropRect({ x: 100, y: 50, width: 201, height: 101 }, 1.5, 1.5, image),
    ).toEqual({
      x: 150,
      y: 75,
      width: 302,
      height: 152,
    });
  });

  it('scale = 2 时尺寸翻倍', () => {
    expect(toCropRect({ x: 10, y: 20, width: 30, height: 40 }, 2, 2, image)).toEqual({
      x: 20,
      y: 40,
      width: 60,
      height: 80,
    });
  });

  it('裁剪框不超出图像边界', () => {
    expect(
      toCropRect({ x: 1900, y: 1060, width: 100, height: 100 }, 2, 2, {
        width: 3840,
        height: 2160,
      }),
    ).toEqual({ x: 3800, y: 2120, width: 40, height: 40 });
  });

  it('选区缩小到不足 1 像素时保底 1 像素', () => {
    const crop = toCropRect({ x: 10, y: 10, width: 0.1, height: 0.1 }, 1, 1, image);
    expect(crop.width).toBeGreaterThanOrEqual(1);
    expect(crop.height).toBeGreaterThanOrEqual(1);
  });

  it('尺寸文案同时显示 CSS 与物理像素', () => {
    expect(selectionLabel({ x: 0, y: 0, width: 100, height: 50 }, 2, 2)).toBe(
      '100 × 50（200 × 100）',
    );
  });
});

describe('工具栏位置', () => {
  const toolbar = { width: 620, height: 84 };
  const viewport = { width: 1920, height: 1080 };

  it('优先放在选区下方', () => {
    const position = toolbarPosition({ x: 800, y: 300, width: 300, height: 200 }, viewport, toolbar);
    expect(position.y).toBe(508);
    expect(position.x).toBe(640);
  });

  it('下方放不下时放到上方', () => {
    const position = toolbarPosition({ x: 800, y: 900, width: 300, height: 150 }, viewport, toolbar);
    expect(position.y).toBe(808);
  });

  it('上下都放不下时放进选区底部并夹取', () => {
    const narrow = { width: 1920, height: 100 };
    const position = toolbarPosition({ x: 800, y: 5, width: 300, height: 90 }, narrow, toolbar);
    expect(position.y).toBe(8);
  });

  it('水平方向夹取到画面内', () => {
    const left = toolbarPosition({ x: 0, y: 100, width: 100, height: 100 }, viewport, toolbar);
    expect(left.x).toBe(8);
    const right = toolbarPosition({ x: 1820, y: 100, width: 100, height: 100 }, viewport, toolbar);
    expect(right.x).toBe(1920 - 620 - 8);
  });
});

describe('文件名', () => {
  it('生成 Quick-YYYYMMDD-HHmmss.png', () => {
    expect(defaultFileName(new Date(2026, 11, 16, 9, 5, 7))).toBe('Quick-20261216-090507.png');
  });
});
