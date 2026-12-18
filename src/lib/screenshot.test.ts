import { describe, expect, it } from 'vitest';
import {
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

describe('悬停窗口命中', () => {
  // 列表顺序即 z-order：最上层在前
  const windows = [
    { x: 100, y: 100, width: 200, height: 150 },
    { x: 0, y: 0, width: 960, height: 540 },
  ];

  it('重叠时命中列表里最上层的窗口', () => {
    expect(windowAt({ x: 150, y: 150 }, windows)).toEqual(windows[0]);
    expect(windowAt({ x: 50, y: 50 }, windows)).toEqual(windows[1]);
  });

  it('边界算命中，完全在外返回 null', () => {
    expect(windowAt({ x: 100, y: 100 }, windows)).toEqual(windows[0]);
    expect(windowAt({ x: 300, y: 250 }, windows)).toEqual(windows[0]);
    expect(windowAt({ x: 1000, y: 200 }, windows)).toBeNull();
  });
});

describe('首帧悬停种子', () => {
  const viewport = { width: 1920, height: 1080 };
  const windows = [
    { x: 400, y: 200, width: 800, height: 600 },
    { x: 0, y: 0, width: 1920, height: 1080 },
  ];

  it('光标命中窗口时用该窗口', () => {
    expect(seedHoverRect({ x: 500, y: 300 }, windows, viewport)).toEqual(windows[0]);
  });

  it('光标未知或落在桌面空白时回退整个视口', () => {
    expect(seedHoverRect(null, windows, viewport)).toEqual({ ...viewport, x: 0, y: 0 });
    expect(seedHoverRect({ x: 2000, y: 900 }, [], viewport)).toEqual({
      x: 0,
      y: 0,
      ...viewport,
    });
  });
});

describe('单击选区', () => {
  const bounds = { width: 1920, height: 1080 };
  const windows = [{ x: 200, y: 120, width: 800, height: 600 }];

  it('命中窗口时直接选中该窗口', () => {
    expect(selectionFromClick({ x: 300, y: 200 }, windows, bounds)).toEqual({
      x: 200,
      y: 120,
      width: 800,
      height: 600,
    });
  });

  it('桌面空白回退整个显示器', () => {
    expect(selectionFromClick({ x: 50, y: 50 }, windows, bounds)).toEqual({
      x: 0,
      y: 0,
      width: 1920,
      height: 1080,
    });
  });

  it('窗口超出画面时裁剪到画面内', () => {
    expect(
      selectionFromClick({ x: 0, y: 0 }, [{ x: -100, y: -100, width: 300, height: 300 }], bounds),
    ).toEqual({ x: 0, y: 0, width: 200, height: 200 });
  });

  it('位移小于阈值算单击，达到阈值算拖拽', () => {
    expect(isClickGesture({ x: 10, y: 10 }, { x: 12, y: 12 })).toBe(true);
    expect(isClickGesture({ x: 10, y: 10 }, { x: 13, y: 13 })).toBe(false);
    expect(isClickGesture({ x: 10, y: 10 }, { x: 10, y: 10 }, 1)).toBe(true);
  });
});

describe('窗口矩形换算', () => {
  it('scale = 1.5 时铺满视口且保留小数', () => {
    const rect = toViewportRect({ x: 0, y: 0, width: 2560, height: 1440 }, 1.5, 1.5);
    expect(rect.x).toBe(0);
    expect(rect.y).toBe(0);
    expect(rect.width).toBeCloseTo(1706.67, 2);
    expect(rect.height).toBe(960);
  });

  it('物理 → CSS → 物理 往返不丢像素', () => {
    const image = { width: 4000, height: 3000 };
    const samples = [
      { x: 100, y: 50, width: 201, height: 101 },
      { x: 0, y: 0, width: 2560, height: 1440 },
      { x: 1919, y: 1079, width: 1, height: 1 },
    ];
    for (const scale of [1, 1.5, 2]) {
      for (const rect of samples) {
        const viewport = toViewportRect(rect, scale, scale);
        expect(toCropRect(viewport, scale, scale, image)).toEqual(rect);
      }
    }
  });

  it('小数宽度按比例保留', () => {
    expect(toViewportRect({ x: 0, y: 0, width: 1, height: 1 }, 2, 2)).toEqual({
      x: 0,
      y: 0,
      width: 0.5,
      height: 0.5,
    });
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
