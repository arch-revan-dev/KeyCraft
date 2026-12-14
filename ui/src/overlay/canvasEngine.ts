import { applyGaussianBlur, applyPixelate } from './blurFilters';

export type AnnotationTool =
  | 'pen'
  | 'arrow'
  | 'rect'
  | 'ellipse'
  | 'line'
  | 'highlighter'
  | 'text'
  | 'step'
  | 'pixelate'
  | 'blur';

export interface SelectionBox {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface AnnotationItem {
  id: number;
  tool: AnnotationTool;
  color: string;
  strokeWidth: number;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  points?: { x: number; y: number }[];
  text?: string;
  stepNumber?: number;
}

export const CALM_COLORS = [
  '#DC2626',
  '#EA580C',
  '#EAB308',
  '#16A34A',
  '#2563EB',
  '#9333EA',
  '#18181B',
  '#FFFFFF',
] as const;

export const STROKE_WIDTHS = [2, 3, 5, 9] as const;

export function getTextFontSize(strokeWidth: number): number {
  if (strokeWidth <= 2) return 15;
  if (strokeWidth <= 3) return 19;
  if (strokeWidth <= 5) return 24;
  return 32;
}

export function normalizeRect(x1: number, y1: number, x2: number, y2: number): SelectionBox {
  const x = Math.min(x1, x2);
  const y = Math.min(y1, y2);
  return {
    x,
    y,
    w: Math.abs(x2 - x1),
    h: Math.abs(y2 - y1),
  };
}

export function constrainPoint(
  tool: AnnotationTool,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  shiftKey: boolean
): { x: number; y: number } {
  if (!shiftKey) return { x: x2, y: y2 };
  const dx = x2 - x1;
  const dy = y2 - y1;

  if (tool === 'line' || tool === 'arrow') {
    const len = Math.hypot(dx, dy);
    if (len < 1) return { x: x2, y: y2 };
    const snap = Math.PI / 12; // 15-degree increments (includes 0, 45, 90)
    const snapped = Math.round(Math.atan2(dy, dx) / snap) * snap;
    return {
      x: x1 + Math.cos(snapped) * len,
      y: y1 + Math.sin(snapped) * len,
    };
  }

  if (tool === 'rect' || tool === 'ellipse') {
    const side = Math.max(Math.abs(dx), Math.abs(dy));
    return {
      x: x1 + (dx >= 0 ? side : -side),
      y: y1 + (dy >= 0 ? side : -side),
    };
  }

  return { x: x2, y: y2 };
}

function traceSmoothPath(
  ctx: CanvasRenderingContext2D,
  pts: { x: number; y: number }[],
  offsetX: number,
  offsetY: number
): void {
  if (pts.length === 0) return;
  if (pts.length === 1) {
    ctx.beginPath();
    ctx.arc(pts[0].x - offsetX, pts[0].y - offsetY, Math.max(1, ctx.lineWidth / 2), 0, Math.PI * 2);
    ctx.fill();
    return;
  }
  ctx.beginPath();
  ctx.moveTo(pts[0].x - offsetX, pts[0].y - offsetY);
  if (pts.length === 2) {
    ctx.lineTo(pts[1].x - offsetX, pts[1].y - offsetY);
  } else {
    for (let i = 1; i < pts.length - 1; i++) {
      const xc = (pts[i].x + pts[i + 1].x) / 2 - offsetX;
      const yc = (pts[i].y + pts[i + 1].y) / 2 - offsetY;
      ctx.quadraticCurveTo(pts[i].x - offsetX, pts[i].y - offsetY, xc, yc);
    }
    const last = pts[pts.length - 1];
    ctx.lineTo(last.x - offsetX, last.y - offsetY);
  }
  ctx.stroke();
}

function applyFastDraftBlur(
  ctx: CanvasRenderingContext2D,
  rx: number,
  ry: number,
  rw: number,
  rh: number
): void {
  const x = Math.max(0, Math.floor(rx));
  const y = Math.max(0, Math.floor(ry));
  const w = Math.min(ctx.canvas.width - x, Math.ceil(rw));
  const h = Math.min(ctx.canvas.height - y, Math.ceil(rh));
  if (w <= 2 || h <= 2) return;

  // Lightweight 1/12 downscale-upscale preview for 60fps interactive drag
  const smallW = Math.max(2, Math.round(w / 12));
  const smallH = Math.max(2, Math.round(h / 12));
  const tmp = document.createElement('canvas');
  tmp.width = smallW;
  tmp.height = smallH;
  const tctx = tmp.getContext('2d');
  if (!tctx) return;

  tctx.imageSmoothingEnabled = true;
  tctx.drawImage(ctx.canvas, x, y, w, h, 0, 0, smallW, smallH);

  ctx.save();
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.imageSmoothingEnabled = true;
  ctx.drawImage(tmp, 0, 0, smallW, smallH, x, y, w, h);
  ctx.restore();
}

function drawDraftFilterFrame(
  ctx: CanvasRenderingContext2D,
  x1: number,
  y1: number,
  x2: number,
  y2: number
): void {
  const r = normalizeRect(x1, y1, x2, y2);
  ctx.save();
  ctx.strokeStyle = 'rgba(255, 255, 255, 0.85)';
  ctx.lineWidth = 1.25;
  ctx.setLineDash([4, 3]);
  ctx.strokeRect(r.x + 0.5, r.y + 0.5, Math.max(0, r.w - 1), Math.max(0, r.h - 1));
  ctx.restore();
}

export function drawAnnotation(
  ctx: CanvasRenderingContext2D,
  item: AnnotationItem,
  offsetX = 0,
  offsetY = 0,
  scaleX = 1,
  scaleY = 1,
  isDraft = false,
  viewZoom = 1,
  viewPanX = 0,
  viewPanY = 0
): void {
  const x1 = item.x1 - offsetX;
  const y1 = item.y1 - offsetY;
  const x2 = item.x2 - offsetX;
  const y2 = item.y2 - offsetY;

  // Pixelate & Gaussian Blur operate on raw physical ImageData pixels (ignoring canvas transform)
  if (item.tool === 'pixelate') {
    const px1 = (x1 * viewZoom + viewPanX) * scaleX;
    const py1 = (y1 * viewZoom + viewPanY) * scaleY;
    const px2 = (x2 * viewZoom + viewPanX) * scaleX;
    const py2 = (y2 * viewZoom + viewPanY) * scaleY;
    const r = normalizeRect(px1, py1, px2, py2);
    applyPixelate(ctx, r.x, r.y, r.w, r.h, Math.max(8, item.strokeWidth * 3 * scaleX * viewZoom));
    if (isDraft) drawDraftFilterFrame(ctx, x1, y1, x2, y2);
    return;
  }

  if (item.tool === 'blur') {
    const px1 = (x1 * viewZoom + viewPanX) * scaleX;
    const py1 = (y1 * viewZoom + viewPanY) * scaleY;
    const px2 = (x2 * viewZoom + viewPanX) * scaleX;
    const py2 = (y2 * viewZoom + viewPanY) * scaleY;
    const r = normalizeRect(px1, py1, px2, py2);
    if (isDraft) {
      applyFastDraftBlur(ctx, r.x, r.y, r.w, r.h);
      drawDraftFilterFrame(ctx, x1, y1, x2, y2);
    } else {
      applyGaussianBlur(ctx, r.x, r.y, r.w, r.h, Math.max(8, item.strokeWidth * 4 * scaleX * viewZoom));
    }
    return;
  }

  ctx.save();
  ctx.strokeStyle = item.color;
  ctx.fillStyle = item.color;
  ctx.lineWidth = item.strokeWidth;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';

  switch (item.tool) {
    case 'pen': {
      const pts = item.points ?? [];
      traceSmoothPath(ctx, pts, offsetX, offsetY);
      break;
    }
    case 'line': {
      ctx.beginPath();
      ctx.moveTo(x1, y1);
      ctx.lineTo(x2, y2);
      ctx.stroke();
      break;
    }
    case 'arrow': {
      const dx = x2 - x1;
      const dy = y2 - y1;
      const len = Math.hypot(dx, dy);
      if (len < 2) break;
      const angle = Math.atan2(dy, dx);
      const headLen = Math.max(12, item.strokeWidth * 3.8);

      ctx.beginPath();
      ctx.moveTo(x1, y1);
      ctx.lineTo(x2 - Math.cos(angle) * (headLen * 0.68), y2 - Math.sin(angle) * (headLen * 0.68));
      ctx.stroke();

      ctx.beginPath();
      ctx.moveTo(x2, y2);
      ctx.lineTo(
        x2 - headLen * Math.cos(angle - Math.PI / 6.2),
        y2 - headLen * Math.sin(angle - Math.PI / 6.2)
      );
      ctx.lineTo(
        x2 - headLen * Math.cos(angle + Math.PI / 6.2),
        y2 - headLen * Math.sin(angle + Math.PI / 6.2)
      );
      ctx.closePath();
      ctx.fill();
      break;
    }
    case 'rect': {
      const r = normalizeRect(x1, y1, x2, y2);
      ctx.strokeRect(r.x, r.y, r.w, r.h);
      break;
    }
    case 'ellipse': {
      const r = normalizeRect(x1, y1, x2, y2);
      ctx.beginPath();
      ctx.ellipse(r.x + r.w / 2, r.y + r.h / 2, r.w / 2, r.h / 2, 0, 0, Math.PI * 2);
      ctx.stroke();
      break;
    }
    case 'highlighter': {
      const pts = item.points ?? [];
      if (pts.length === 0) break;
      ctx.globalAlpha = 0.36;
      ctx.lineWidth = Math.max(14, item.strokeWidth * 4.5);
      traceSmoothPath(ctx, pts, offsetX, offsetY);
      break;
    }
    case 'text': {
      if (!item.text) break;
      const fontSize = getTextFontSize(item.strokeWidth);
      const lineHeight = Math.round(fontSize * 1.28);
      ctx.font = `600 ${fontSize}px -apple-system, BlinkMacSystemFont, "Segoe UI Variable", "Segoe UI", sans-serif`;
      ctx.textBaseline = 'top';
      ctx.textAlign = 'left';

      const isDarkText = item.color.toUpperCase() === '#18181B';
      const lines = item.text.split(/\r?\n/);

      // Crisp contrast outline + subtle shadow so text stays legible on both dark & light screens
      ctx.lineWidth = Math.max(2.5, fontSize * 0.14);
      ctx.strokeStyle = isDarkText ? 'rgba(255, 255, 255, 0.85)' : 'rgba(12, 12, 16, 0.72)';
      ctx.lineJoin = 'round';
      ctx.miterLimit = 2;

      for (let i = 0; i < lines.length; i++) {
        const ly = y1 + i * lineHeight;
        ctx.strokeText(lines[i], x1, ly);
      }

      ctx.shadowColor = isDarkText ? 'rgba(255, 255, 255, 0.35)' : 'rgba(0, 0, 0, 0.35)';
      ctx.shadowBlur = 2;
      ctx.fillStyle = item.color;
      for (let i = 0; i < lines.length; i++) {
        const ly = y1 + i * lineHeight;
        ctx.fillText(lines[i], x1, ly);
      }
      break;
    }
    case 'step': {
      const num = item.stepNumber ?? 1;
      const rad = Math.max(12, Math.round(10 + item.strokeWidth * 0.9));
      const isWhite = item.color.toUpperCase() === '#FFFFFF';
      const isYellow = item.color.toUpperCase() === '#EAB308';
      const fg = isWhite || isYellow ? '#18181B' : '#FFFFFF';

      ctx.shadowColor = 'rgba(0, 0, 0, 0.35)';
      ctx.shadowBlur = 4;
      ctx.shadowOffsetY = 1;
      ctx.beginPath();
      ctx.arc(x1, y1, rad, 0, Math.PI * 2);
      ctx.fill();

      ctx.shadowColor = 'transparent';
      ctx.lineWidth = 1.75;
      ctx.strokeStyle = isWhite ? '#18181B' : '#FFFFFF';
      ctx.stroke();

      ctx.fillStyle = fg;
      ctx.font = `700 ${Math.round(rad * 0.96)}px -apple-system, BlinkMacSystemFont, "Segoe UI Variable", sans-serif`;
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(String(num), x1, y1 + 0.5);
      break;
    }
  }

  ctx.restore();
}

export function exportSelectionToPng(
  bgImage: HTMLImageElement | HTMLCanvasElement,
  selection: SelectionBox,
  annotations: AnnotationItem[],
  scaleX = 1,
  scaleY = 1,
  format: 'png' | 'jpeg' = 'png'
): string {
  const sx = Math.max(0, Math.round(selection.x * scaleX));
  const sy = Math.max(0, Math.round(selection.y * scaleY));
  const sw = Math.max(1, Math.round(selection.w * scaleX));
  const sh = Math.max(1, Math.round(selection.h * scaleY));

  const out = document.createElement('canvas');
  out.width = sw;
  out.height = sh;
  const ctx = out.getContext('2d')!;
  ctx.imageSmoothingEnabled = false;

  // Copy exact 1:1 native physical desktop pixels (lossless, zero blur/pixelation)
  ctx.drawImage(bgImage, sx, sy, sw, sh, 0, 0, sw, sh);

  ctx.save();
  ctx.setTransform(scaleX, 0, 0, scaleY, 0, 0);
  for (const item of annotations) {
    drawAnnotation(ctx, item, selection.x, selection.y, scaleX, scaleY, false);
  }
  ctx.restore();

  return format === 'jpeg' ? out.toDataURL('image/jpeg', 0.95) : out.toDataURL('image/png');
}
