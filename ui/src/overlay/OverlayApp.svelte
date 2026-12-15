<script lang="ts">
  import { onMount } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import {
    Pencil,
    ArrowUpRight,
    Square,
    Circle,
    Minus,
    Highlighter,
    Type,
    Hash,
    Grid2x2,
    Droplets,
    Undo2,
    Redo2,
    Trash2,
    Crop,
    Copy,
    Save,
    Pin,
    Layers,
    Check,
    X,
    GripHorizontal,
    Hand,
    ZoomIn,
    ZoomOut,
  } from 'lucide-svelte';
  import {
    getCaptureImageDataUrl,
    getCaptureMetadata,
    getPinThumbnailUrl,
    isTauriRuntime,
    listPinnedScreenshots,
    pinCopy,
    pinDelete,
    pinDropOnScreen,
    pinOpenEditor,
    pinSaveEdited,
    pinSetVisible,
    pinsSetAllVisible,
    screenshotClose,
    screenshotCopyPng,
    screenshotOverlayReady,
    screenshotPinPng,
    screenshotReveal,
    screenshotSavePng,
  } from '../lib/ipc';
  import type { CaptureMetadata, PinSummary } from '../lib/types';
  import PinFolderDock from './PinFolderDock.svelte';
  import {
    CALM_COLORS,
    STROKE_WIDTHS,
    constrainPoint,
    drawAnnotation,
    exportSelectionToPng,
    getTextFontSize,
    normalizeRect,
    type AnnotationItem,
    type AnnotationTool,
    type SelectionBox,
  } from './canvasEngine';

  type ResizeHandle = 'nw' | 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w' | 'move';

  const TOOL_STORAGE_KEY = 'kc_overlay_last_tool';
  const HANDLE_RADIUS = 4.5;
  const HANDLE_HIT = 14;
  const EDGE_HIT = 7;
  const MIN_SEL_SIZE = 12;
  const MIN_ZOOM = 1;
  const MAX_ZOOM = 8;

  const TOOLS: {
    id: AnnotationTool;
    label: string;
    shortcut: string;
    code: string;
    altCode: string;
    icon: typeof Pencil;
  }[] = [
    { id: 'pen', label: 'Кисть', shortcut: '1 / P', code: 'Digit1', altCode: 'KeyP', icon: Pencil },
    { id: 'arrow', label: 'Стрелка', shortcut: '2 / A', code: 'Digit2', altCode: 'KeyA', icon: ArrowUpRight },
    { id: 'rect', label: 'Прямоугольник', shortcut: '3 / R', code: 'Digit3', altCode: 'KeyR', icon: Square },
    { id: 'ellipse', label: 'Эллипс', shortcut: '4 / E', code: 'Digit4', altCode: 'KeyE', icon: Circle },
    { id: 'line', label: 'Линия', shortcut: '5 / L', code: 'Digit5', altCode: 'KeyL', icon: Minus },
    { id: 'highlighter', label: 'Маркер', shortcut: '6 / H', code: 'Digit6', altCode: 'KeyH', icon: Highlighter },
    { id: 'text', label: 'Текст', shortcut: '7 / T', code: 'Digit7', altCode: 'KeyT', icon: Type },
    { id: 'step', label: 'Нумерация 1, 2, 3', shortcut: '8 / N', code: 'Digit8', altCode: 'KeyN', icon: Hash },
    { id: 'pixelate', label: 'Пикселизация', shortcut: '9 / X', code: 'Digit9', altCode: 'KeyX', icon: Grid2x2 },
    { id: 'blur', label: 'Размытие', shortcut: '0 / G', code: 'Digit0', altCode: 'KeyG', icon: Droplets },
  ];

  function loadInitialTool(): AnnotationTool {
    try {
      const saved = localStorage.getItem(TOOL_STORAGE_KEY) as AnnotationTool | null;
      if (saved && TOOLS.some((t) => t.id === saved)) return saved;
    } catch {
      // Ignore storage errors
    }
    return 'pen';
  }

  let rootEl = $state<HTMLDivElement | null>(null);
  let canvasEl = $state<HTMLCanvasElement | null>(null);
  let loupeEl = $state<HTMLCanvasElement | null>(null);
  let bgSource: HTMLImageElement | HTMLCanvasElement | null = null;
  let bakedCanvas: HTMLCanvasElement | null = null;
  let rafId: number | null = null;
  let scaleX = $state(1);
  let scaleY = $state(1);

  let meta = $state<CaptureMetadata | null>(null);
  let selection = $state<SelectionBox | null>(null);
  let phase = $state<'selecting' | 'annotating'>('selecting');
  let activeTool = $state<AnnotationTool>(loadInitialTool());
  let activeColor = $state<string>('#DC2626');
  let strokeWidth = $state<number>(3);

  let annotations = $state<AnnotationItem[]>([]);
  let redoStack = $state<AnnotationItem[]>([]);
  let draftItem = $state<AnnotationItem | null>(null);
  let nextId = 1;
  let stepCounter = 1;

  let draggingSelection = $state(false);
  let dragStart = { x: 0, y: 0 };
  let activeResize = $state<ResizeHandle | null>(null);
  let resizeOriginSel: SelectionBox | null = null;
  let resizeStart = { x: 0, y: 0 };
  let hoverHandle = $state<ResizeHandle | null>(null);
  let spaceHeld = $state(false);
  let cursor = $state({ x: 0, y: 0, visible: false });

  let zoom = $state(1);
  let panX = $state(0);
  let panY = $state(0);
  let panning = $state(false);
  let panMode = $state(false);
  let panStart = { x: 0, y: 0, panX: 0, panY: 0 };
  let strokeWheelAccum = 0;
  let lastTouchpadScrollAt = 0;
  let lastWheelAt = 0;
  let wheelGestureMode: 'none' | 'pan' | 'zoom' = 'none';
  let rightPress: { x: number; y: number; panX: number; panY: number; dragged: boolean } | null = null;
  let contextMenu = $state<{ x: number; y: number } | null>(null);
  const activeTouches = new Map<number, { x: number; y: number }>();
  let pinchTouchPrev: { dist: number; midX: number; midY: number } | null = null;

  let loupeHex = $state('#000000');
  let colorToast = $state<string | null>(null);
  let colorToastTimer: ReturnType<typeof setTimeout> | null = null;

  $effect(() => {
    if (zoom <= 1 && panMode) {
      panMode = false;
    }
  });

  let textPrompt = $state<{ id: number; x: number; y: number; value: string } | null>(null);
  let textPromptSeq = 0;
  let textInputEl = $state<HTMLTextAreaElement | null>(null);
  let draggingText = false;
  let textDragOffset = { x: 0, y: 0 };

  let toolbarWidth = $state(860);
  let toolbarHeight = $state(42);
  let viewportW = $state(typeof window !== 'undefined' ? window.innerWidth : 1280);
  let viewportH = $state(typeof window !== 'undefined' ? window.innerHeight : 720);

  let pins = $state<PinSummary[]>([]);
  let sessionPinnedBoxes = $state<{ id: number; box: SelectionBox }[]>([]);
  let folderOpen = $state(false);
  let folderMotion = $state<'idle' | 'catching' | 'bouncing' | 'pulling'>('idle');
  let draggingPin = $state<{
    pin: PinSummary;
    src: string;
    startX: number;
    startY: number;
    x: number;
    y: number;
    w: number;
    h: number;
    moved: boolean;
  } | null>(null);
  let flyGhost = $state<{
    id: number;
    src: string;
    mode: 'in' | 'out';
    fromX: number;
    fromY: number;
    fromW: number;
    fromH: number;
    toX: number;
    toY: number;
    toW: number;
    toH: number;
  } | null>(null);
  let flySeq = 0;
  let folderMotionTimer: ReturnType<typeof setTimeout> | null = null;
  let flyTimer: ReturnType<typeof setTimeout> | null = null;
  let pinEditPending = false;

  const EDGE_DROP_PX = 92;
  const isPinEditMode = $derived(meta?.edit_pin_id != null);
  const dropArmed = $derived(
    (activeResize === 'move' && !isPinEditMode && cursor.x <= EDGE_DROP_PX) ||
      (draggingPin !== null && draggingPin.moved && draggingPin.x <= EDGE_DROP_PX)
  );
  const dropHint = $derived(
    draggingPin !== null ? 'Отпустите — в папку' : 'Отпустите — в папочку'
  );

  let lastFocusedPromptId = 0;
  $effect(() => {
    const prompt = textPrompt;
    const el = textInputEl;
    if (prompt && el && prompt.id !== lastFocusedPromptId) {
      lastFocusedPromptId = prompt.id;
      requestAnimationFrame(() => {
        el.focus();
        resizeTextArea(el);
      });
    } else if (!prompt) {
      lastFocusedPromptId = 0;
    }
  });

  function selectTool(tool: AnnotationTool) {
    commitTextPrompt();
    activeTool = tool;
    try {
      localStorage.setItem(TOOL_STORAGE_KEY, tool);
    } catch {
      // Ignore storage errors
    }
  }

  function screenToWorld(sx: number, sy: number): { x: number; y: number } {
    return {
      x: (sx - panX) / zoom,
      y: (sy - panY) / zoom,
    };
  }

  function worldToScreen(wx: number, wy: number): { x: number; y: number } {
    return {
      x: wx * zoom + panX,
      y: wy * zoom + panY,
    };
  }

  function clampPan(nx: number, ny: number, z: number): { x: number; y: number } {
    if (z <= 1) return { x: 0, y: 0 };
    const minX = viewportW - viewportW * z;
    const minY = viewportH - viewportH * z;
    return {
      x: Math.max(minX, Math.min(0, nx)),
      y: Math.max(minY, Math.min(0, ny)),
    };
  }

  function setZoomAt(nextZoom: number, anchorSx: number, anchorSy: number) {
    const clamped = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, Math.round(nextZoom * 100) / 100));
    if (clamped === zoom) return;
    const worldX = (anchorSx - panX) / zoom;
    const worldY = (anchorSy - panY) / zoom;
    zoom = clamped;
    const p = clampPan(anchorSx - worldX * clamped, anchorSy - worldY * clamped, clamped);
    panX = p.x;
    panY = p.y;
    if (textPrompt && textInputEl) {
      requestAnimationFrame(() => resizeTextArea(textInputEl));
    }
    scheduleRedraw();
  }

  function zoomBy(factor: number, anchorSx?: number, anchorSy?: number) {
    const ax = anchorSx ?? (cursor.visible ? cursor.x : viewportW / 2);
    const ay = anchorSy ?? (cursor.visible ? cursor.y : viewportH / 2);
    setZoomAt(zoom * factor, ax, ay);
  }

  function resetZoom() {
    if (zoom === 1 && panX === 0 && panY === 0 && !panMode) return;
    zoom = 1;
    panX = 0;
    panY = 0;
    panMode = false;
    if (textPrompt && textInputEl) {
      requestAnimationFrame(() => resizeTextArea(textInputEl));
    }
    scheduleRedraw();
  }

  function resizeTextArea(el: HTMLTextAreaElement | null) {
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.max(28, el.scrollHeight)}px`;
    const lines = el.value.split('\n');
    const longest = Math.max(8, ...lines.map((l) => l.length));
    const fontSize = getTextFontSize(strokeWidth) * zoom;
    const desiredW = Math.min(Math.max(150, longest * fontSize * 0.64 + 28), Math.max(180, viewportW - 40));
    el.style.width = `${Math.round(desiredW)}px`;
  }

  function stepStrokeWidth(delta: number) {
    let closestIdx = 0;
    let bestDist = Infinity;
    for (let i = 0; i < STROKE_WIDTHS.length; i++) {
      const dist = Math.abs(STROKE_WIDTHS[i] - strokeWidth);
      if (dist < bestDist) {
        bestDist = dist;
        closestIdx = i;
      }
    }
    const nextIdx = Math.max(0, Math.min(STROKE_WIDTHS.length - 1, closestIdx + delta));
    strokeWidth = STROKE_WIDTHS[nextIdx];
    if (textPrompt && textInputEl) {
      requestAnimationFrame(() => resizeTextArea(textInputEl));
    }
  }

  function createDevPreviewBackdrop(w: number, h: number): HTMLCanvasElement {
    const c = document.createElement('canvas');
    c.width = w;
    c.height = h;
    const ctx = c.getContext('2d')!;
    ctx.fillStyle = '#EAEAE7';
    ctx.fillRect(0, 0, w, h);

    ctx.fillStyle = '#FFFFFF';
    ctx.strokeStyle = 'rgba(0,0,0,0.1)';
    ctx.lineWidth = 1;
    ctx.fillRect(80, 60, w - 160, h - 120);
    ctx.strokeRect(80, 60, w - 160, h - 120);

    ctx.fillStyle = '#18181B';
    ctx.font = '600 18px -apple-system, BlinkMacSystemFont, "Segoe UI Variable", sans-serif';
    ctx.fillText('KeyCraft Screenshot Preview Canvas', 112, 108);
    ctx.fillStyle = '#636369';
    ctx.font = '13px "Cascadia Code", monospace';
    ctx.fillText('api_token = "kc_demo_49a8f12c9b0e"   // Попробуйте кисть, текст или размытие', 112, 144);
    ctx.fillText('email     = "team@keycraft.local"', 112, 170);
    return c;
  }

  function buildPinEditBackdrop(
    img: HTMLImageElement,
    cssW: number,
    cssH: number
  ): { canvas: HTMLCanvasElement; sel: SelectionBox } {
    const dpr = window.devicePixelRatio || 1;
    const basePhysW = Math.max(1, Math.round(cssW * dpr));
    const basePhysH = Math.max(1, Math.round(cssH * dpr));
    const imgW = Math.max(1, img.naturalWidth || meta?.width || 320);
    const imgH = Math.max(1, img.naturalHeight || meta?.height || 200);
    // Keep 100% native 1:1 pin resolution without downscaling, expanding virtual studio canvas if needed
    const k = Math.max(1, (imgW + 160) / basePhysW, (imgH + 220) / basePhysH);
    const canvasW = Math.max(1, Math.round(basePhysW * k));
    const canvasH = Math.max(1, Math.round(basePhysH * k));
    const canvas = document.createElement('canvas');
    canvas.width = canvasW;
    canvas.height = canvasH;
    const ctx = canvas.getContext('2d')!;

    ctx.fillStyle = '#121216';
    ctx.fillRect(0, 0, canvasW, canvasH);

    const ox = Math.floor((canvasW - imgW) / 2);
    const oy = Math.floor((canvasH - imgH) / 2);

    ctx.imageSmoothingEnabled = false;
    ctx.drawImage(img, 0, 0, imgW, imgH, ox, oy, imgW, imgH);

    const sx = canvasW / Math.max(1, cssW);
    const sy = canvasH / Math.max(1, cssH);
    return {
      canvas,
      sel: {
        x: ox / sx,
        y: oy / sy,
        w: imgW / sx,
        h: imgH / sy,
      },
    };
  }

  async function refreshPins() {
    try {
      pins = await listPinnedScreenshots();
    } catch {
      // Ignore transient errors
    }
  }

  function triggerFlyAnimation(
    params: {
      src: string;
      mode: 'in' | 'out';
      fromX: number;
      fromY: number;
      fromW: number;
      fromH: number;
      toX: number;
      toY: number;
      toW: number;
      toH: number;
    },
    onComplete?: () => void
  ) {
    if (flyTimer !== null) clearTimeout(flyTimer);
    if (folderMotionTimer !== null) clearTimeout(folderMotionTimer);

    flyGhost = { id: ++flySeq, ...params };
    if (params.mode === 'in') {
      folderMotion = 'catching';
      folderMotionTimer = setTimeout(() => {
        folderMotion = 'bouncing';
        folderMotionTimer = setTimeout(() => {
          folderMotion = 'idle';
        }, 420);
      }, 280);
      flyTimer = setTimeout(() => {
        flyGhost = null;
        onComplete?.();
      }, 370);
    } else {
      folderMotion = 'pulling';
      flyTimer = setTimeout(() => {
        flyGhost = null;
        onComplete?.();
      }, 360);
      folderMotionTimer = setTimeout(() => {
        folderMotion = 'idle';
      }, 420);
    }
  }

  function syncCanvasScale(): { cssW: number; cssH: number } {
    const cssW = Math.max(1, window.innerWidth);
    const cssH = Math.max(1, window.innerHeight);
    viewportW = cssW;
    viewportH = cssH;
    if (canvasEl && bgSource) {
      const physW =
        bgSource instanceof HTMLImageElement
          ? bgSource.naturalWidth || meta?.width || Math.round(cssW * (window.devicePixelRatio || 1))
          : bgSource.width;
      const physH =
        bgSource instanceof HTMLImageElement
          ? bgSource.naturalHeight || meta?.height || Math.round(cssH * (window.devicePixelRatio || 1))
          : bgSource.height;
      if (canvasEl.width !== physW || canvasEl.height !== physH) {
        canvasEl.width = physW;
        canvasEl.height = physH;
      }
      scaleX = physW / cssW;
      scaleY = physH / cssH;
    }
    return { cssW, cssH };
  }

  function rebuildBakedCanvas() {
    if (!canvasEl || !bgSource) {
      bakedCanvas = null;
      return;
    }
    const physW = canvasEl.width;
    const physH = canvasEl.height;
    if (physW < 1 || physH < 1) return;

    if (!bakedCanvas) {
      bakedCanvas = document.createElement('canvas');
    }
    if (bakedCanvas.width !== physW || bakedCanvas.height !== physH) {
      bakedCanvas.width = physW;
      bakedCanvas.height = physH;
    }
    const bctx = bakedCanvas.getContext('2d');
    if (!bctx) return;

    bctx.setTransform(1, 0, 0, 1, 0, 0);
    bctx.imageSmoothingEnabled = false;
    bctx.clearRect(0, 0, physW, physH);
    bctx.drawImage(bgSource, 0, 0, physW, physH);

    if (annotations.length > 0) {
      bctx.save();
      bctx.setTransform(scaleX, 0, 0, scaleY, 0, 0);
      bctx.imageSmoothingEnabled = true;
      for (const item of annotations) {
        drawAnnotation(bctx, item, 0, 0, scaleX, scaleY, false);
      }
      bctx.restore();
    }
  }

  function scheduleRedraw() {
    if (rafId !== null) return;
    rafId = requestAnimationFrame(() => {
      rafId = null;
      redraw();
    });
  }

  onMount(() => {
    let activeCaptureId = 0;
    let fallbackTimer: ReturnType<typeof setTimeout> | null = null;
    let unlistenOpen: (() => void) | null = null;
    let unlistenClear: (() => void) | null = null;
    let unlistenPins: (() => void) | null = null;

    const clearFallbackTimer = () => {
      if (fallbackTimer !== null) {
        clearTimeout(fallbackTimer);
        fallbackTimer = null;
      }
    };

    const resetOverlayState = () => {
      clearFallbackTimer();
      if (flyTimer !== null) {
        clearTimeout(flyTimer);
        flyTimer = null;
      }
      if (folderMotionTimer !== null) {
        clearTimeout(folderMotionTimer);
        folderMotionTimer = null;
      }
      if (rafId !== null) {
        cancelAnimationFrame(rafId);
        rafId = null;
      }
      activeCaptureId = 0;
      bgSource = null;
      bakedCanvas = null;
      meta = null;
      selection = null;
      sessionPinnedBoxes = [];
      phase = 'selecting';
      annotations = [];
      redoStack = [];
      draftItem = null;
      textPrompt = null;
      draggingSelection = false;
      activeResize = null;
      hoverHandle = null;
      spaceHeld = false;
      draggingText = false;
      folderOpen = false;
      draggingPin = null;
      flyGhost = null;
      folderMotion = 'idle';
      pinEditPending = false;
      zoom = 1;
      panX = 0;
      panY = 0;
      panning = false;
      panMode = false;
      strokeWheelAccum = 0;
      lastTouchpadScrollAt = 0;
      lastWheelAt = 0;
      wheelGestureMode = 'none';
      rightPress = null;
      contextMenu = null;
      activeTouches.clear();
      pinchTouchPrev = null;
      colorToast = null;
      if (colorToastTimer !== null) {
        clearTimeout(colorToastTimer);
        colorToastTimer = null;
      }
      stepCounter = 1;
      cursor = { x: 0, y: 0, visible: false };
      if (canvasEl) {
        const ctx = canvasEl.getContext('2d');
        ctx?.clearRect(0, 0, canvasEl.width, canvasEl.height);
      }
    };

    const loadCapture = (m: CaptureMetadata) => {
      if (activeCaptureId === m.capture_id) return;
      clearFallbackTimer();
      if (flyTimer !== null) {
        clearTimeout(flyTimer);
        flyTimer = null;
      }
      if (folderMotionTimer !== null) {
        clearTimeout(folderMotionTimer);
        folderMotionTimer = null;
      }
      activeCaptureId = m.capture_id;
      meta = m;
      selection = null;
      sessionPinnedBoxes = [];
      phase = 'selecting';
      annotations = [];
      redoStack = [];
      draftItem = null;
      textPrompt = null;
      draggingSelection = false;
      activeResize = null;
      hoverHandle = null;
      spaceHeld = false;
      draggingText = false;
      folderOpen = false;
      draggingPin = null;
      flyGhost = null;
      folderMotion = 'idle';
      pinEditPending = false;
      zoom = 1;
      panX = 0;
      panY = 0;
      panning = false;
      panMode = false;
      strokeWheelAccum = 0;
      lastTouchpadScrollAt = 0;
      lastWheelAt = 0;
      wheelGestureMode = 'none';
      rightPress = null;
      contextMenu = null;
      activeTouches.clear();
      pinchTouchPrev = null;
      colorToast = null;
      if (colorToastTimer !== null) {
        clearTimeout(colorToastTimer);
        colorToastTimer = null;
      }
      stepCounter = 1;
      cursor = { x: 0, y: 0, visible: false };
      activeColor = m.default_color || '#DC2626';
      strokeWidth = m.default_stroke_width || 3;
      void refreshPins();

      const img = new Image();
      img.crossOrigin = 'anonymous';
      let usedFallback = false;
      let loaded = false;

      const triggerDataUrlFallback = async () => {
        if (usedFallback || loaded || activeCaptureId !== m.capture_id) return;
        usedFallback = true;
        clearFallbackTimer();
        try {
          const dataUrl = await getCaptureImageDataUrl();
          if (dataUrl && !loaded && activeCaptureId === m.capture_id) {
            img.crossOrigin = null;
            img.src = dataUrl;
          }
        } catch {
          // Capture may have already been dismissed
        }
      };

      img.onload = () => {
        if (activeCaptureId !== m.capture_id) return;
        loaded = true;
        clearFallbackTimer();
        const cssW = Math.max(1, window.innerWidth);
        const cssH = Math.max(1, window.innerHeight);
        if (m.edit_pin_id != null) {
          const studio = buildPinEditBackdrop(img, cssW, cssH);
          bgSource = studio.canvas;
          syncCanvasScale();
          selection = studio.sel;
          phase = 'annotating';
        } else {
          bgSource = img;
          const dims = syncCanvasScale();
          initSelectionForMode(m, dims.cssW, dims.cssH, scaleX, scaleY);
        }
        rebuildBakedCanvas();
        redraw();
        void screenshotReveal(m.capture_id);
        requestAnimationFrame(() => {
          if (activeCaptureId !== m.capture_id) return;
          const next = syncCanvasScale();
          if (m.edit_pin_id != null && annotations.length === 0) {
            const studio = buildPinEditBackdrop(img, next.cssW, next.cssH);
            bgSource = studio.canvas;
            syncCanvasScale();
            selection = studio.sel;
            phase = 'annotating';
          } else if (m.mode === 'fullscreen' || m.mode === 'window') {
            initSelectionForMode(m, next.cssW, next.cssH, scaleX, scaleY);
          }
          rebuildBakedCanvas();
          redraw();
        });
      };
      img.onerror = () => {
        void triggerDataUrlFallback();
      };

      fallbackTimer = setTimeout(() => {
        void triggerDataUrlFallback();
      }, 350);
      img.src = `http://keycraft-capture.localhost/frame?id=${m.capture_id}`;
    };

    const pullPendingIfNeeded = async () => {
      if (!isTauriRuntime()) return;
      try {
        const fresh = await getCaptureMetadata();
        if (fresh && fresh.capture_id !== activeCaptureId) {
          loadCapture(fresh);
        }
      } catch {
        // No pending capture active
      }
    };

    const onWindowFocus = () => {
      if (!bgSource) {
        void pullPendingIfNeeded();
      }
    };

    const onVisibilityChange = () => {
      if (!document.hidden && !bgSource) {
        void pullPendingIfNeeded();
      }
    };

    const kcWin = window as Window & {
      __kcLoadPending?: () => void;
      __kcClearOverlay?: () => void;
    };
    kcWin.__kcLoadPending = () => {
      void pullPendingIfNeeded();
    };
    kcWin.__kcClearOverlay = () => {
      resetOverlayState();
    };

    (async () => {
      if (isTauriRuntime()) {
        try {
          unlistenOpen = await listen<CaptureMetadata>('overlay-open', (ev) => {
            loadCapture(ev.payload);
          });
          unlistenClear = await listen('overlay-clear', () => {
            resetOverlayState();
          });
          unlistenPins = await listen<PinSummary[]>('pins-changed', (ev) => {
            pins = ev.payload;
          });
        } catch {
          // Non-fatal: window.__kcLoadPending + focus listener still deliver captures
        }
        void refreshPins();
        const pending = await screenshotOverlayReady();
        if (pending) {
          loadCapture(pending);
        }
      } else {
        const cssW = Math.max(1, window.innerWidth);
        const cssH = Math.max(1, window.innerHeight);
        const dpr = window.devicePixelRatio || 1;
        const physW = Math.round(cssW * dpr);
        const physH = Math.round(cssH * dpr);
        bgSource = createDevPreviewBackdrop(physW, physH);
        syncCanvasScale();
        selection = { x: 96, y: 74, w: Math.min(640, cssW - 192), h: Math.min(320, cssH - 200) };
        phase = 'annotating';
        rebuildBakedCanvas();
        redraw();
        void refreshPins();
      }
    })();

    const onResize = () => {
      if (!bgSource) return;
      const { cssW, cssH } = syncCanvasScale();
      const clamped = clampPan(panX, panY, zoom);
      panX = clamped.x;
      panY = clamped.y;
      if (meta && (meta.mode === 'fullscreen' || meta.mode === 'window') && annotations.length === 0) {
        initSelectionForMode(meta, cssW, cssH, scaleX, scaleY);
      }
      rebuildBakedCanvas();
      redraw();
    };

    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;

      // Always intercept Ctrl+/-/0 so WebView2 never scales the DOM toolbar
      if (mod && (e.code === 'Equal' || e.code === 'NumpadAdd')) {
        e.preventDefault();
        zoomBy(1.25);
        return;
      }
      if (mod && (e.code === 'Minus' || e.code === 'NumpadSubtract')) {
        e.preventDefault();
        zoomBy(1 / 1.25);
        return;
      }
      if (mod && (e.code === 'Digit0' || e.code === 'Numpad0')) {
        e.preventDefault();
        resetZoom();
        return;
      }

      if (textPrompt) {
        if (e.key === 'Escape') {
          e.preventDefault();
          textPrompt = null;
        }
        return;
      }

      if (e.code === 'Space' && !e.repeat) {
        spaceHeld = true;
        return;
      }

      if (e.key === 'Escape') {
        e.preventDefault();
        if (contextMenu) {
          contextMenu = null;
        } else if (folderOpen) {
          folderOpen = false;
        } else {
          screenshotClose();
        }
        return;
      }

      if (mod && e.code === 'KeyA') {
        e.preventDefault();
        selection = { x: 0, y: 0, w: viewportW, h: viewportH };
        phase = 'annotating';
        redraw();
        return;
      }

      if (mod && e.code === 'KeyZ') {
        e.preventDefault();
        if (e.shiftKey) redo();
        else undo();
        return;
      }

      if (mod && e.code === 'KeyY') {
        e.preventDefault();
        redo();
        return;
      }

      if (e.key === 'Enter') {
        if (selection && selection.w > 4 && selection.h > 4) {
          e.preventDefault();
          if (isPinEditMode) {
            void handleSaveEditedPin();
          } else {
            void handleCopy();
          }
        }
        return;
      }

      if (mod && e.code === 'KeyC') {
        if (selection && selection.w > 4 && selection.h > 4) {
          e.preventDefault();
          void handleCopy();
        }
        return;
      }

      if (mod && e.code === 'KeyS') {
        if (selection && selection.w > 4 && selection.h > 4) {
          e.preventDefault();
          handleSave();
        }
        return;
      }

      if (mod || e.altKey) return;

      if (e.code === 'Equal' || e.code === 'NumpadAdd') {
        e.preventDefault();
        zoomBy(1.25);
        return;
      }

      if (e.code === 'Minus' || e.code === 'NumpadSubtract') {
        e.preventDefault();
        zoomBy(1 / 1.25);
        return;
      }

      if (e.code === 'BracketLeft') {
        e.preventDefault();
        stepStrokeWidth(-1);
        return;
      }

      if (e.code === 'BracketRight') {
        e.preventDefault();
        stepStrokeWidth(1);
        return;
      }

      if (phase === 'selecting' && e.code === 'KeyC' && cursor.visible && meta?.show_magnifier) {
        e.preventDefault();
        void copyLoupeColor();
        return;
      }

      // Layout-independent tool shortcuts (work on both RU and EN layouts)
      if (phase === 'annotating') {
        const matched = TOOLS.find((t) => t.code === e.code || t.altCode === e.code);
        if (matched) {
          e.preventDefault();
          selectTool(matched.id);
        }
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code === 'Space') {
        spaceHeld = false;
      }
    };

    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    window.addEventListener('resize', onResize);
    window.addEventListener('focus', onWindowFocus);
    window.addEventListener('wheel', onWheel, { passive: false });
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => {
      clearFallbackTimer();
      if (rafId !== null) cancelAnimationFrame(rafId);
      if (flyTimer !== null) clearTimeout(flyTimer);
      if (folderMotionTimer !== null) clearTimeout(folderMotionTimer);
      if (colorToastTimer !== null) clearTimeout(colorToastTimer);
      delete kcWin.__kcLoadPending;
      delete kcWin.__kcClearOverlay;
      unlistenOpen?.();
      unlistenClear?.();
      unlistenPins?.();
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
      window.removeEventListener('resize', onResize);
      window.removeEventListener('focus', onWindowFocus);
      window.removeEventListener('wheel', onWheel);
      document.removeEventListener('visibilitychange', onVisibilityChange);
    };
  });

  function initSelectionForMode(
    m: CaptureMetadata,
    cssW: number,
    cssH: number,
    sx: number,
    sy: number
  ) {
    if (m.mode === 'fullscreen') {
      selection = { x: 0, y: 0, w: cssW, h: cssH };
      phase = 'annotating';
    } else if (m.mode === 'window' && m.active_window_rect) {
      const r = m.active_window_rect;
      const rawX = (r.x - m.origin_x) / sx;
      const rawY = (r.y - m.origin_y) / sy;
      const rawW = r.width / sx;
      const rawH = r.height / sy;
      const x = Math.max(0, Math.min(cssW - 16, rawX));
      const y = Math.max(0, Math.min(cssH - 16, rawY));
      const right = Math.min(cssW, rawX + rawW);
      const bottom = Math.min(cssH, rawY + rawH);
      selection = {
        x,
        y,
        w: Math.max(16, right - x),
        h: Math.max(16, bottom - y),
      };
      phase = 'annotating';
    }
  }

  function getHandleCoords(s: SelectionBox): Record<Exclude<ResizeHandle, 'move'>, { x: number; y: number }> {
    const mx = s.x + s.w / 2;
    const my = s.y + s.h / 2;
    return {
      nw: { x: s.x, y: s.y },
      n: { x: mx, y: s.y },
      ne: { x: s.x + s.w, y: s.y },
      e: { x: s.x + s.w, y: my },
      se: { x: s.x + s.w, y: s.y + s.h },
      s: { x: mx, y: s.y + s.h },
      sw: { x: s.x, y: s.y + s.h },
      w: { x: s.x, y: my },
    };
  }

  function hitTestSelectionHandle(screenX: number, screenY: number, s: SelectionBox): ResizeHandle | null {
    const handles = getHandleCoords(s);
    const order: Exclude<ResizeHandle, 'move'>[] = ['nw', 'ne', 'se', 'sw', 'n', 'e', 's', 'w'];
    for (const h of order) {
      const sp = worldToScreen(handles[h].x, handles[h].y);
      if (Math.hypot(screenX - sp.x, screenY - sp.y) <= HANDLE_HIT) {
        return h;
      }
    }
    // Also allow grabbing anywhere along the 4 selection edges (essential on Precision Touchpads)
    const tl = worldToScreen(s.x, s.y);
    const br = worldToScreen(s.x + s.w, s.y + s.h);
    if (screenX >= tl.x - EDGE_HIT && screenX <= br.x + EDGE_HIT && screenY >= tl.y - EDGE_HIT && screenY <= br.y + EDGE_HIT) {
      if (Math.abs(screenY - tl.y) <= EDGE_HIT) return 'n';
      if (Math.abs(screenY - br.y) <= EDGE_HIT) return 's';
      if (Math.abs(screenX - tl.x) <= EDGE_HIT) return 'w';
      if (Math.abs(screenX - br.x) <= EDGE_HIT) return 'e';
    }
    return null;
  }

  function cursorForHandle(h: ResizeHandle | null): string {
    switch (h) {
      case 'nw':
      case 'se':
        return 'nwse-resize';
      case 'ne':
      case 'sw':
        return 'nesw-resize';
      case 'n':
      case 's':
        return 'ns-resize';
      case 'e':
      case 'w':
        return 'ew-resize';
      case 'move':
        return 'move';
      default:
        return '';
    }
  }

  const rootCursor = $derived.by(() => {
    if (draggingPin?.moved) return 'grabbing';
    if (panning) return 'grabbing';
    if ((spaceHeld || panMode) && zoom > 1) return 'grab';
    if (activeResize) return cursorForHandle(activeResize);
    if (phase === 'selecting') return 'crosshair';
    const wcur = screenToWorld(cursor.x, cursor.y);
    if (spaceHeld && selection && pointInSelection(wcur.x, wcur.y)) return 'move';
    if (hoverHandle) return cursorForHandle(hoverHandle);
    if (selection && pointInSelection(wcur.x, wcur.y)) {
      if (activeTool === 'text') return 'text';
      return 'crosshair';
    }
    return 'default';
  });

  function redraw() {
    if (!canvasEl || !bgSource) return;
    const ctx = canvasEl.getContext('2d');
    if (!ctx) return;

    const physW = canvasEl.width;
    const physH = canvasEl.height;
    const cssW = physW / scaleX;
    const cssH = physH / scaleY;

    // 1. Clear & draw desktop capture with camera zoom/pan (pixel-crisp at 100% and >=200%)
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = '#121216';
    ctx.fillRect(0, 0, physW, physH);

    ctx.setTransform(zoom, 0, 0, zoom, panX * scaleX, panY * scaleY);
    ctx.imageSmoothingEnabled = zoom > 1 && zoom < 2;
    ctx.drawImage(bgSource, 0, 0, physW, physH);

    // 2. Switch to world CSS coordinates for dim mask & annotations
    ctx.setTransform(zoom * scaleX, 0, 0, zoom * scaleY, panX * scaleX, panY * scaleY);
    ctx.imageSmoothingEnabled = true;

    ctx.fillStyle = 'rgba(10, 10, 14, 0.50)';
    if (!selection || selection.w < 2 || selection.h < 2) {
      ctx.fillRect(0, 0, cssW, cssH);
    } else {
      const s = selection;
      ctx.fillRect(0, 0, cssW, s.y);
      ctx.fillRect(0, s.y + s.h, cssW, cssH - (s.y + s.h));
      ctx.fillRect(0, s.y, s.x, s.h);
      ctx.fillRect(s.x + s.w, s.y, cssW - (s.x + s.w), s.h);

      // Blit pre-baked committed annotations inside selection (60-144fps even with blurs & zoom)
      ctx.save();
      ctx.beginPath();
      ctx.rect(s.x, s.y, s.w, s.h);
      ctx.clip();

      if (bakedCanvas && annotations.length > 0) {
        const sx = Math.max(0, Math.floor(s.x * scaleX));
        const sy = Math.max(0, Math.floor(s.y * scaleY));
        const sw = Math.min(physW - sx, Math.ceil(s.w * scaleX));
        const sh = Math.min(physH - sy, Math.ceil(s.h * scaleY));
        if (sw > 0 && sh > 0) {
          ctx.save();
          ctx.setTransform(zoom, 0, 0, zoom, panX * scaleX, panY * scaleY);
          ctx.imageSmoothingEnabled = zoom > 1 && zoom < 2;
          ctx.drawImage(bakedCanvas, sx, sy, sw, sh, sx, sy, sw, sh);
          ctx.restore();
        }
      }

      if (draftItem) {
        drawAnnotation(ctx, draftItem, 0, 0, scaleX, scaleY, true, zoom, panX, panY);
      }
      ctx.restore();

      // 3. Draw crisp 1.5px selection border & 8 handles in screen space so chrome never scales huge
      const topLeft = worldToScreen(s.x, s.y);
      const swScreen = s.w * zoom;
      const shScreen = s.h * zoom;

      ctx.setTransform(scaleX, 0, 0, scaleY, 0, 0);
      ctx.strokeStyle = 'rgba(0, 0, 0, 0.45)';
      ctx.lineWidth = 2.5;
      ctx.strokeRect(topLeft.x + 0.5, topLeft.y + 0.5, Math.max(0, swScreen - 1), Math.max(0, shScreen - 1));

      ctx.strokeStyle = '#4F8BFF';
      ctx.lineWidth = 1.5;
      ctx.strokeRect(topLeft.x + 0.5, topLeft.y + 0.5, Math.max(0, swScreen - 1), Math.max(0, shScreen - 1));

      if (phase === 'annotating' && !draftItem && swScreen >= 24 && shScreen >= 24) {
        const handles = getHandleCoords(s);
        ctx.save();
        for (const key of Object.keys(handles) as Exclude<ResizeHandle, 'move'>[]) {
          const sp = worldToScreen(handles[key].x, handles[key].y);
          const isHot = hoverHandle === key || activeResize === key;
          ctx.beginPath();
          ctx.arc(sp.x, sp.y, isHot ? HANDLE_RADIUS + 1.2 : HANDLE_RADIUS, 0, Math.PI * 2);
          ctx.fillStyle = isHot ? '#4F8BFF' : '#FFFFFF';
          ctx.shadowColor = 'rgba(0, 0, 0, 0.35)';
          ctx.shadowBlur = 3;
          ctx.fill();
          ctx.shadowColor = 'transparent';
          ctx.lineWidth = 1.5;
          ctx.strokeStyle = isHot ? '#FFFFFF' : '#2563EB';
          ctx.stroke();
        }
        ctx.restore();
      }
    }

    if (sessionPinnedBoxes.length > 0 && !isPinEditMode) {
      ctx.save();
      ctx.setTransform(scaleX, 0, 0, scaleY, 0, 0);
      for (let i = 0; i < sessionPinnedBoxes.length; i++) {
        const sb = sessionPinnedBoxes[i].box;
        const tl = worldToScreen(sb.x, sb.y);
        const sw = sb.w * zoom;
        const sh = sb.h * zoom;
        ctx.strokeStyle = 'rgba(96, 165, 250, 0.85)';
        ctx.lineWidth = 1.5;
        ctx.setLineDash([5, 4]);
        ctx.strokeRect(tl.x + 0.5, tl.y + 0.5, Math.max(0, sw - 1), Math.max(0, sh - 1));
        ctx.setLineDash([]);
        const label = `Закреп #${i + 1}`;
        ctx.font = '600 11px -apple-system, BlinkMacSystemFont, "Segoe UI Variable", sans-serif';
        const tw = ctx.measureText(label).width;
        const bx = Math.max(6, Math.min(cssW - tw - 16, tl.x + 4));
        const by = Math.max(6, Math.min(cssH - 24, tl.y + 4));
        ctx.fillStyle = 'rgba(20, 24, 34, 0.88)';
        ctx.fillRect(bx, by, tw + 12, 19);
        ctx.strokeStyle = 'rgba(96, 165, 250, 0.55)';
        ctx.lineWidth = 1;
        ctx.strokeRect(bx + 0.5, by + 0.5, tw + 11, 18);
        ctx.fillStyle = '#bfdbfe';
        ctx.fillText(label, bx + 6, by + 13);
      }
      ctx.restore();
    }

    if (phase === 'selecting' && meta?.show_magnifier && cursor.visible) {
      drawMagnifier();
    }
  }

  function drawMagnifier() {
    if (!loupeEl || !bgSource) return;
    const lctx = loupeEl.getContext('2d', { willReadFrequently: true });
    if (!lctx) return;
    const size = 104;
    const zoomFactor = 6;
    const sample = Math.floor(size / zoomFactor);
    const wcur = screenToWorld(cursor.x, cursor.y);
    const sx = Math.round(wcur.x * scaleX - sample / 2);
    const sy = Math.round(wcur.y * scaleY - sample / 2);

    lctx.imageSmoothingEnabled = false;
    lctx.clearRect(0, 0, size, size);
    lctx.drawImage(bgSource, sx, sy, sample, sample, 0, 0, size, size);

    const mid = size / 2;
    try {
      const px = lctx.getImageData(mid, mid, 1, 1).data;
      const hex =
        '#' +
        [px[0], px[1], px[2]]
          .map((v) => v.toString(16).padStart(2, '0'))
          .join('')
          .toUpperCase();
      if (hex !== loupeHex) loupeHex = hex;
    } catch {
      // Ignore if canvas is tainted or unavailable
    }

    lctx.strokeStyle = 'rgba(79, 139, 255, 0.9)';
    lctx.lineWidth = 1;
    lctx.beginPath();
    lctx.moveTo(mid, 0);
    lctx.lineTo(mid, size);
    lctx.moveTo(0, mid);
    lctx.lineTo(size, mid);
    lctx.stroke();
  }

  async function copyLoupeColor() {
    const hex = loupeHex;
    try {
      await navigator.clipboard.writeText(hex);
    } catch {
      // Fallback copy via temporary input if clipboard API is unavailable
      const ta = document.createElement('textarea');
      ta.value = hex;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      ta.remove();
    }
    colorToast = hex;
    if (colorToastTimer !== null) clearTimeout(colorToastTimer);
    colorToastTimer = setTimeout(() => {
      colorToast = null;
      colorToastTimer = null;
    }, 1400);
  }

  function pointInSelection(x: number, y: number): boolean {
    if (!selection) return false;
    return x >= selection.x && x <= selection.x + selection.w && y >= selection.y && y <= selection.y + selection.h;
  }

  function beginMoveSelection(e: PointerEvent) {
    if (!selection) return;
    e.preventDefault();
    e.stopPropagation();
    commitTextPrompt();
    activeResize = 'move';
    resizeOriginSel = { ...selection };
    resizeStart = screenToWorld(e.clientX, e.clientY);
    rootEl?.setPointerCapture(e.pointerId);
  }

  function onPointerDown(e: PointerEvent) {
    if (contextMenu) {
      e.preventDefault();
      contextMenu = null;
      return;
    }
    if (folderOpen) {
      folderOpen = false;
    }

    // Multi-touch 2-finger pinch & pan on touchscreens
    if (e.pointerType === 'touch') {
      activeTouches.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (activeTouches.size === 2) {
        e.preventDefault();
        draggingSelection = false;
        draftItem = null;
        activeResize = null;
        const pts = Array.from(activeTouches.values());
        pinchTouchPrev = {
          dist: Math.max(1, Math.hypot(pts[1].x - pts[0].x, pts[1].y - pts[0].y)),
          midX: (pts[0].x + pts[1].x) / 2,
          midY: (pts[0].y + pts[1].y) / 2,
        };
        return;
      }
    }

    // Right-click / two-finger touchpad tap: drag to pan when zoomed, tap to open quick menu
    if (e.button === 2) {
      e.preventDefault();
      rightPress = { x: e.clientX, y: e.clientY, panX, panY, dragged: false };
      rootEl?.setPointerCapture(e.pointerId);
      return;
    }

    // Middle-click drag pans smoothly when zoomed in
    if (e.button === 1 && zoom > 1) {
      e.preventDefault();
      panning = true;
      panStart = { x: e.clientX, y: e.clientY, panX, panY };
      rootEl?.setPointerCapture(e.pointerId);
      return;
    }

    if (e.button !== 0) return;

    // Space + left drag (or Hand mode on touchpad) pans canvas when zoomed in
    if ((spaceHeld || panMode) && zoom > 1) {
      e.preventDefault();
      panning = true;
      panStart = { x: e.clientX, y: e.clientY, panX, panY };
      rootEl?.setPointerCapture(e.pointerId);
      return;
    }

    // If text prompt is open, clicking outside commits it cleanly and stops (no accidental stray stroke)
    if (textPrompt) {
      e.preventDefault();
      commitTextPrompt();
      return;
    }

    const wpt = screenToWorld(e.clientX, e.clientY);
    const x = Math.max(0, Math.min(viewportW, wpt.x));
    const y = Math.max(0, Math.min(viewportH, wpt.y));

    if (phase === 'selecting') {
      e.preventDefault();
      draggingSelection = true;
      dragStart = { x, y };
      selection = { x, y, w: 0, h: 0 };
      rootEl?.setPointerCapture(e.pointerId);
      scheduleRedraw();
      return;
    }

    if (!selection) return;

    // 1. Check 8 resize handles first (hit-tested in screen space for consistent grab feel at any zoom)
    const handle = hitTestSelectionHandle(e.clientX, e.clientY, selection);
    if (handle) {
      e.preventDefault();
      activeResize = handle;
      resizeOriginSel = { ...selection };
      resizeStart = { x, y };
      rootEl?.setPointerCapture(e.pointerId);
      scheduleRedraw();
      return;
    }

    // 2. Space + drag inside selection moves the selection frame (at 100% zoom)
    if (spaceHeld && pointInSelection(x, y)) {
      beginMoveSelection(e);
      return;
    }

    if (!pointInSelection(x, y)) return;

    // 3. Step badge tool: instant click stamp
    if (activeTool === 'step') {
      e.preventDefault();
      annotations = [
        ...annotations,
        {
          id: nextId++,
          tool: 'step',
          color: activeColor,
          strokeWidth,
          x1: x,
          y1: y,
          x2: x,
          y2: y,
          stepNumber: stepCounter++,
        },
      ];
      redoStack = [];
      rebuildBakedCanvas();
      redraw();
      return;
    }

    // 4. Text tool: preventDefault is CRITICAL so browser doesn't steal focus away from newly mounted textarea!
    if (activeTool === 'text') {
      e.preventDefault();
      const minY = selection.y + selection.h > 70 ? Math.max(32 / zoom, selection.y + 4 / zoom) : selection.y + 4 / zoom;
      const clampedX = Math.max(selection.x + 2, Math.min(viewportW - 80 / zoom, x));
      const clampedY = Math.max(minY, Math.min(viewportH - 36 / zoom, y));
      textPrompt = { id: ++textPromptSeq, x: clampedX, y: clampedY, value: '' };
      return;
    }

    // 5. All drag-based tools (pen, highlighter, arrow, rect, ellipse, line, pixelate, blur)
    e.preventDefault();
    rootEl?.setPointerCapture(e.pointerId);
    const isFreehand = activeTool === 'pen' || activeTool === 'highlighter';
    draftItem = {
      id: nextId++,
      tool: activeTool,
      color: activeColor,
      strokeWidth,
      x1: x,
      y1: y,
      x2: x,
      y2: y,
      points: isFreehand ? [{ x, y }] : undefined,
    };
    scheduleRedraw();
  }

  function applyResizeDelta(wx: number, wy: number) {
    if (!activeResize || !resizeOriginSel) return;
    const orig = resizeOriginSel;
    const dx = wx - resizeStart.x;
    const dy = wy - resizeStart.y;

    if (activeResize === 'move') {
      const nx = Math.max(0, Math.min(viewportW - orig.w, orig.x + dx));
      const ny = Math.max(0, Math.min(viewportH - orig.h, orig.y + dy));
      selection = { x: nx, y: ny, w: orig.w, h: orig.h };
      return;
    }

    let left = orig.x;
    let top = orig.y;
    let right = orig.x + orig.w;
    let bottom = orig.y + orig.h;

    if (activeResize.includes('w')) left = Math.max(0, Math.min(right - MIN_SEL_SIZE, orig.x + dx));
    if (activeResize.includes('e')) right = Math.min(viewportW, Math.max(left + MIN_SEL_SIZE, orig.x + orig.w + dx));
    if (activeResize.includes('n')) top = Math.max(0, Math.min(bottom - MIN_SEL_SIZE, orig.y + dy));
    if (activeResize.includes('s')) bottom = Math.min(viewportH, Math.max(top + MIN_SEL_SIZE, orig.y + orig.h + dy));

    selection = { x: left, y: top, w: right - left, h: bottom - top };
  }

  function onPointerMove(e: PointerEvent) {
    const sx = e.clientX;
    const sy = e.clientY;
    cursor = { x: sx, y: sy, visible: true };

    if (e.pointerType === 'touch' && activeTouches.has(e.pointerId)) {
      activeTouches.set(e.pointerId, { x: sx, y: sy });
      if (activeTouches.size === 2 && pinchTouchPrev) {
        const pts = Array.from(activeTouches.values());
        const dist = Math.max(1, Math.hypot(pts[1].x - pts[0].x, pts[1].y - pts[0].y));
        const midX = (pts[0].x + pts[1].x) / 2;
        const midY = (pts[0].y + pts[1].y) / 2;
        const factor = Math.max(0.75, Math.min(1.32, dist / pinchTouchPrev.dist));
        const dx = midX - pinchTouchPrev.midX;
        const dy = midY - pinchTouchPrev.midY;
        const nextZoom = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, zoom * factor));
        const wx = (midX - panX) / zoom;
        const wy = (midY - panY) / zoom;
        zoom = nextZoom;
        const clamped = clampPan(midX - wx * nextZoom + dx, midY - wy * nextZoom + dy, nextZoom);
        panX = clamped.x;
        panY = clamped.y;
        pinchTouchPrev = { dist, midX, midY };
        scheduleRedraw();
        return;
      }
    }

    if (rightPress) {
      if (!rightPress.dragged && zoom > 1 && Math.hypot(sx - rightPress.x, sy - rightPress.y) >= 5) {
        rightPress.dragged = true;
        panning = true;
        panStart = { x: rightPress.x, y: rightPress.y, panX: rightPress.panX, panY: rightPress.panY };
      }
      if (rightPress.dragged) {
        const p = clampPan(panStart.panX + (sx - panStart.x), panStart.panY + (sy - panStart.y), zoom);
        panX = p.x;
        panY = p.y;
        scheduleRedraw();
      }
      return;
    }

    if (draggingPin) {
      const moved =
        draggingPin.moved || Math.hypot(sx - draggingPin.startX, sy - draggingPin.startY) >= 6;
      if (moved && !draggingPin.moved) {
        folderOpen = false;
      }
      draggingPin = { ...draggingPin, x: sx, y: sy, moved };
      return;
    }

    if (panning) {
      const p = clampPan(panStart.panX + (sx - panStart.x), panStart.panY + (sy - panStart.y), zoom);
      panX = p.x;
      panY = p.y;
      scheduleRedraw();
      return;
    }

    const wpt = screenToWorld(sx, sy);
    const x = Math.max(0, Math.min(viewportW, wpt.x));
    const y = Math.max(0, Math.min(viewportH, wpt.y));

    if (draggingText && textPrompt) {
      textPrompt = {
        ...textPrompt,
        x: Math.max(2, Math.min(viewportW - 60 / zoom, x - textDragOffset.x)),
        y: Math.max(2, Math.min(viewportH - 28 / zoom, y - textDragOffset.y)),
      };
      return;
    }

    if (draggingSelection) {
      selection = normalizeRect(dragStart.x, dragStart.y, x, y);
      scheduleRedraw();
      return;
    }

    if (activeResize) {
      applyResizeDelta(x, y);
      scheduleRedraw();
      return;
    }

    if (draftItem) {
      if (draftItem.points) {
        const last = draftItem.points[draftItem.points.length - 1];
        if (!last || Math.hypot(x - last.x, y - last.y) >= 1.5 / zoom) {
          draftItem.points.push({ x, y });
          draftItem.x2 = x;
          draftItem.y2 = y;
          scheduleRedraw();
        }
      } else {
        const pt = constrainPoint(draftItem.tool, draftItem.x1, draftItem.y1, x, y, e.shiftKey);
        draftItem.x2 = pt.x;
        draftItem.y2 = pt.y;
        scheduleRedraw();
      }
      return;
    }

    if (phase === 'annotating' && selection && !textPrompt) {
      const nextHover = hitTestSelectionHandle(sx, sy, selection);
      if (nextHover !== hoverHandle) {
        hoverHandle = nextHover;
        scheduleRedraw();
      }
    } else if (phase === 'selecting') {
      scheduleRedraw();
    }
  }

  function onPointerUp(e: PointerEvent) {
    if (rootEl?.hasPointerCapture(e.pointerId)) {
      rootEl.releasePointerCapture(e.pointerId);
    }

    if (e.pointerType === 'touch') {
      activeTouches.delete(e.pointerId);
      if (activeTouches.size < 2) {
        pinchTouchPrev = null;
      }
    }

    if (rightPress) {
      const rp = rightPress;
      rightPress = null;
      if (rp.dragged) {
        panning = false;
      } else {
        const menuW = 224;
        const menuH = phase === 'annotating' ? 276 : 190;
        contextMenu = {
          x: Math.max(8, Math.min(viewportW - menuW - 8, e.clientX)),
          y: Math.max(8, Math.min(viewportH - menuH - 8, e.clientY)),
        };
      }
      return;
    }

    if (draggingPin) {
      const dp = draggingPin;
      draggingPin = null;
      if (!dp.moved) {
        void handleEditPin(dp.pin);
      } else if (dp.x <= EDGE_DROP_PX) {
        void handleTuckPinDirect(dp.pin);
      } else {
        void handleDropPinToScreen(dp);
      }
      return;
    }

    if (panning) {
      panning = false;
      return;
    }

    if (draggingText) {
      draggingText = false;
      textInputEl?.focus();
      return;
    }

    if (draggingSelection) {
      draggingSelection = false;
      if (selection && selection.w >= MIN_SEL_SIZE / zoom && selection.h >= MIN_SEL_SIZE / zoom) {
        phase = 'annotating';
      } else {
        selection = null;
      }
      redraw();
      return;
    }

    if (activeResize) {
      const wasMove = activeResize === 'move';
      const droppedIntoFolder = wasMove && !isPinEditMode && e.clientX <= EDGE_DROP_PX;
      activeResize = null;
      resizeOriginSel = null;
      if (droppedIntoFolder) {
        void handlePin('stash');
        return;
      }
      redraw();
      return;
    }

    if (draftItem) {
      const item = draftItem;
      draftItem = null;
      const isFreehand = item.tool === 'pen' || item.tool === 'highlighter';
      const dist = Math.hypot(item.x2 - item.x1, item.y2 - item.y1);
      // Allow single-click dots for pen, discard accidental micro-clicks on geometric/blur tools
      const shouldCommit = item.tool === 'pen' || (isFreehand ? (item.points?.length ?? 0) >= 2 : dist >= 3 / zoom);
      if (shouldCommit) {
        annotations = [...annotations, item];
        redoStack = [];
        rebuildBakedCanvas();
      }
      redraw();
    }
  }

  function onPointerCancel(e: PointerEvent) {
    if (rootEl?.hasPointerCapture(e.pointerId)) {
      rootEl.releasePointerCapture(e.pointerId);
    }
    activeTouches.delete(e.pointerId);
    pinchTouchPrev = null;
    rightPress = null;
    draggingPin = null;
    panning = false;
    draggingText = false;
    if (draggingSelection) {
      draggingSelection = false;
      selection = null;
    }
    activeResize = null;
    resizeOriginSel = null;
    draftItem = null;
    redraw();
  }

  function onWheel(e: WheelEvent) {
    // Let the pin folder drawer scroll its thumbnail list natively with two fingers
    if ((e.target as HTMLElement | null)?.closest('.edge-dock')) {
      return;
    }

    e.preventDefault();
    if (contextMenu) {
      contextMenu = null;
    }

    if (e.shiftKey && phase === 'annotating') {
      strokeWheelAccum += e.deltaY;
      if (Math.abs(strokeWheelAccum) >= 36) {
        stepStrokeWidth(strokeWheelAccum < 0 ? 1 : -1);
        strokeWheelAccum = 0;
      }
      return;
    }

    // Precision Touchpad pinch-to-zoom (ctrlKey), Ctrl+wheel, or Alt+2-finger vertical zoom
    if (e.ctrlKey || e.altKey) {
      const factor =
        Math.abs(e.deltaY) < 48
          ? Math.max(0.75, Math.min(1.32, Math.exp(-e.deltaY * 0.016)))
          : e.deltaY < 0
            ? 1.2
            : 1 / 1.2;
      zoomBy(factor, e.clientX, e.clientY);
      return;
    }

    const now = performance.now();
    const absX = Math.abs(e.deltaX);
    const absY = Math.abs(e.deltaY);
    const isDiscreteMouseNotch =
      e.deltaMode !== 0 ||
      (absX === 0 &&
        absY >= 50 &&
        (absY % 50 === 0 || absY % 120 === 0 || Math.abs(absY % (100 / 3)) < 0.08));
    const isTouchpadScroll =
      absX > 0 ||
      !isDiscreteMouseNotch ||
      now - lastTouchpadScrollAt < 220;

    if (isTouchpadScroll) {
      if (now - lastWheelAt > 260) {
        // New two-finger gesture: at 100% zoom, vertical two-finger swipe zooms right in;
        // when already zoomed (>100%), two-finger swipe smoothly pans in all directions.
        wheelGestureMode =
          zoom <= 1.001 && absY >= absX * 1.35 && e.deltaY < 0 ? 'zoom' : 'pan';
      }
      lastTouchpadScrollAt = now;
      lastWheelAt = now;

      if (wheelGestureMode === 'zoom') {
        const factor = Math.max(0.78, Math.min(1.28, Math.exp(-e.deltaY * 0.0085)));
        zoomBy(factor, e.clientX, e.clientY);
      } else if (zoom > 1) {
        const clamped = clampPan(panX - e.deltaX, panY - e.deltaY, zoom);
        panX = clamped.x;
        panY = clamped.y;
        scheduleRedraw();
      }
      return;
    }

    // Standard discrete mouse wheel zooms smoothly toward cursor
    zoomBy(e.deltaY < 0 ? 1.2 : 1 / 1.2, e.clientX, e.clientY);
  }

  function commitTextPrompt() {
    if (!textPrompt) return;
    const val = textPrompt.value.trimEnd();
    if (val.trim()) {
      annotations = [
        ...annotations,
        {
          id: nextId++,
          tool: 'text',
          color: activeColor,
          strokeWidth,
          x1: textPrompt.x,
          y1: textPrompt.y,
          x2: textPrompt.x,
          y2: textPrompt.y,
          text: val,
        },
      ];
      redoStack = [];
      rebuildBakedCanvas();
    }
    textPrompt = null;
    redraw();
  }

  function undo() {
    if (annotations.length === 0) return;
    const popped = annotations[annotations.length - 1];
    annotations = annotations.slice(0, -1);
    redoStack = [...redoStack, popped];
    if (popped.tool === 'step' && stepCounter > 1) stepCounter -= 1;
    rebuildBakedCanvas();
    redraw();
  }

  function redo() {
    if (redoStack.length === 0) return;
    const item = redoStack[redoStack.length - 1];
    redoStack = redoStack.slice(0, -1);
    annotations = [...annotations, item];
    if (item.tool === 'step') stepCounter += 1;
    rebuildBakedCanvas();
    redraw();
  }

  function clearAnnotations() {
    if (annotations.length === 0 && !textPrompt) return;
    textPrompt = null;
    annotations = [];
    redoStack = [];
    stepCounter = 1;
    rebuildBakedCanvas();
    redraw();
  }

  function restartSelection() {
    commitTextPrompt();
    selection = null;
    phase = 'selecting';
    hoverHandle = null;
    redraw();
  }

  function renderExport(format: 'png' | 'jpeg' = 'png'): string | null {
    if (!bgSource || !selection || selection.w < 2 || selection.h < 2) return null;
    syncCanvasScale();
    return exportSelectionToPng(bgSource, selection, annotations, scaleX, scaleY, format);
  }

  async function handleCopy() {
    commitTextPrompt();
    const png = renderExport('png');
    if (png) await screenshotCopyPng(png);
  }

  async function handleSave() {
    commitTextPrompt();
    const png = renderExport('png');
    if (!png) return;
    const fmt = meta?.image_format ?? 'png';
    const fileData = fmt === 'jpeg' ? renderExport('jpeg') : null;
    await screenshotSavePng(png, fileData);
  }

  async function handlePin(mode: 'pin_close' | 'pin_more' | 'stash' = 'pin_close') {
    if (pinEditPending) return;
    commitTextPrompt();
    const png = renderExport('png');
    if (!png || !selection) return;

    const selSnapshot: SelectionBox = { ...selection };
    const sx = (meta?.origin_x ?? 0) + Math.round(selection.x * scaleX);
    const sy = (meta?.origin_y ?? 0) + Math.round(selection.y * scaleY);
    const tl = worldToScreen(selection.x, selection.y);
    const fromW = Math.max(40, Math.min(viewportW, selection.w * zoom));
    const fromH = Math.max(30, Math.min(viewportH, selection.h * zoom));

    pinEditPending = true;

    if (mode === 'stash') {
      try {
        await screenshotPinPng(png, sx, sy, true, false);
        await refreshPins();
      } catch {
        // Ignore
      }
      selection = null;
      phase = 'selecting';
      annotations = [];
      redoStack = [];
      draftItem = null;
      stepCounter = 1;
      rebuildBakedCanvas();
      redraw();
      triggerFlyAnimation(
        {
          src: png,
          mode: 'in',
          fromX: tl.x,
          fromY: tl.y,
          fromW,
          fromH,
          toX: 8,
          toY: Math.round(viewportH / 2 - 20),
          toW: 44,
          toH: 34,
        },
        () => {
          pinEditPending = false;
        }
      );
      return;
    }

    if (mode === 'pin_more') {
      try {
        await screenshotPinPng(png, sx, sy, false, false);
        sessionPinnedBoxes = [...sessionPinnedBoxes, { id: ++flySeq, box: selSnapshot }];
        await refreshPins();
        folderMotion = 'bouncing';
        if (folderMotionTimer !== null) clearTimeout(folderMotionTimer);
        folderMotionTimer = setTimeout(() => {
          folderMotion = 'idle';
        }, 420);
      } catch {
        // Ignore
      } finally {
        pinEditPending = false;
      }
      selection = null;
      phase = 'selecting';
      annotations = [];
      redoStack = [];
      draftItem = null;
      stepCounter = 1;
      rebuildBakedCanvas();
      redraw();
      return;
    }

    // Immediate desktop pin & close overlay (backend pins first, then atomically closes overlay)
    try {
      await screenshotPinPng(png, sx, sy, false, true);
      await refreshPins();
    } finally {
      pinEditPending = false;
    }
  }

  async function handleSaveEditedPin() {
    if (meta?.edit_pin_id == null) return;
    commitTextPrompt();
    const png = renderExport('png');
    if (!png) return;
    const pinId = meta.edit_pin_id;
    await pinSaveEdited(pinId, png);
    await refreshPins();
    if (!isTauriRuntime()) {
      meta = { ...meta, edit_pin_id: null, mode: 'region' };
    }
  }

  function startDragPinFromFolder(pin: PinSummary, e: PointerEvent) {
    const aspect = Math.max(0.35, Math.min(2.8, pin.width / Math.max(1, pin.height)));
    const w = Math.min(240, Math.max(120, Math.round(pin.width * 0.45)));
    const h = Math.min(180, Math.max(84, Math.round(w / aspect)));
    if (e.pointerId && rootEl) {
      try {
        rootEl.setPointerCapture(e.pointerId);
      } catch {
        // Synthetic pointer event from keyboard
      }
    }
    draggingPin = {
      pin,
      src: getPinThumbnailUrl(pin),
      startX: e.clientX,
      startY: e.clientY,
      x: e.clientX,
      y: e.clientY,
      w,
      h,
      moved: false,
    };
  }

  async function handleDropPinToScreen(dp: NonNullable<typeof draggingPin>) {
    const pinScale = dp.pin.scale || 1;
    const realW = Math.round(dp.pin.width * pinScale);
    const realH = Math.round(dp.pin.height * pinScale);
    const physX = (meta?.origin_x ?? 0) + Math.round(dp.x * scaleX - realW / 2);
    const physY = (meta?.origin_y ?? 0) + Math.round(dp.y * scaleY - realH / 2);
    const shouldClose = phase === 'selecting' && !isPinEditMode && sessionPinnedBoxes.length === 0;
    await pinDropOnScreen(dp.pin.id, physX, physY, shouldClose);
    await refreshPins();
  }

  async function handleShowPinDirect(pin: PinSummary) {
    await pinSetVisible(pin.id, true);
    await refreshPins();
  }

  async function handleTuckPinDirect(pin: PinSummary) {
    folderMotion = 'bouncing';
    if (folderMotionTimer !== null) clearTimeout(folderMotionTimer);
    folderMotionTimer = setTimeout(() => {
      folderMotion = 'idle';
    }, 380);
    await pinSetVisible(pin.id, false);
    await refreshPins();
  }

  async function handleEditPin(pin: PinSummary) {
    folderOpen = false;
    if (isTauriRuntime()) {
      await pinOpenEditor(pin.id);
      return;
    }
    // Dev preview fallback: load pin directly into Pin Edit Mode
    const src = getPinThumbnailUrl(pin);
    const img = new Image();
    img.onload = () => {
      const studio = buildPinEditBackdrop(img, viewportW, viewportH);
      meta = {
        capture_id: Date.now(),
        origin_x: 0,
        origin_y: 0,
        width: pin.width,
        height: pin.height,
        mode: 'pin_edit',
        active_window_rect: null,
        visible_windows: [],
        show_magnifier: false,
        default_color: activeColor,
        default_stroke_width: strokeWidth,
        image_format: 'png',
        edit_pin_id: pin.id,
      };
      bgSource = studio.canvas;
      annotations = [];
      redoStack = [];
      draftItem = null;
      textPrompt = null;
      zoom = 1;
      panX = 0;
      panY = 0;
      syncCanvasScale();
      selection = studio.sel;
      phase = 'annotating';
      rebuildBakedCanvas();
      redraw();
    };
    img.src = src;
  }

  async function handleCopyPin(pin: PinSummary) {
    await pinCopy(pin.id);
  }

  async function handleDeletePin(pin: PinSummary) {
    await pinDelete(pin.id);
    await refreshPins();
  }

  async function handleShowAllPins() {
    pins = await pinsSetAllVisible(true);
  }

  async function handleTuckAllPins() {
    pins = await pinsSetAllVisible(false);
  }

  const dimPillPos = $derived.by(() => {
    if (!selection) return { left: 8, top: 8 };
    const tl = worldToScreen(selection.x, selection.y);
    const aboveFits = tl.y >= 34;
    const left = Math.max(8, Math.min(viewportW - 120, aboveFits ? tl.x : tl.x + 10));
    const top = Math.max(8, Math.min(viewportH - 32, aboveFits ? tl.y - 28 : tl.y + 10));
    return { left, top };
  });

  const toolbarPos = $derived.by(() => {
    if (!selection) return { left: 12, top: 12 };
    const tl = worldToScreen(selection.x, selection.y);
    const selW = selection.w * zoom;
    const selH = selection.h * zoom;
    const barW = Math.min(Math.max(toolbarWidth, 680), viewportW - 16);
    const barH = Math.max(toolbarHeight, 40);
    const idealLeft = tl.x + (selW - barW) / 2;
    const left = Math.max(8, Math.min(viewportW - barW - 8, idealLeft));

    const below = tl.y + selH + 12;
    if (below + barH <= viewportH - 8 && below >= 46) {
      return { left, top: below };
    }

    const above = tl.y - barH - 12;
    if (above >= 8 && above + barH <= viewportH - 8) {
      return { left, top: above };
    }

    // Full-height or zoomed selection: dock neatly inside bottom-center
    const insideBottom = Math.max(46, Math.min(viewportH - barH - 14, tl.y + selH - barH - 14));
    return { left, top: insideBottom };
  });

  const activeTextFontSize = $derived(getTextFontSize(strokeWidth));
  const isDrawingOrResizing = $derived(draftItem !== null || activeResize !== null);
  const worldCursor = $derived(screenToWorld(cursor.x, cursor.y));
  const zoomPercent = $derived(Math.round(zoom * 100));
</script>

<div
  bind:this={rootEl}
  class="overlay-root"
  role="application"
  aria-label="Редактор скриншота"
  style={`cursor:${rootCursor}`}
  onpointerdown={onPointerDown}
  onpointermove={onPointerMove}
  onpointerup={onPointerUp}
  onpointercancel={onPointerCancel}
  oncontextmenu={(e) => e.preventDefault()}
>
  <canvas bind:this={canvasEl} class="stage"></canvas>

  {#if isPinEditMode}
    <div class="hint-pill edit-banner">
      <Pin size={13} strokeWidth={1.8} />
      <span>Редактирование закрепа #{meta?.edit_pin_id}</span>
      <span class="hint-sep"></span>
      <kbd>Enter</kbd>
      <span>сохранить</span>
      <span class="hint-sep"></span>
      <kbd>Esc</kbd>
      <span>отмена</span>
    </div>
  {:else if sessionPinnedBoxes.length > 0}
    <div
      class="hint-pill multi-pin-banner"
      role="toolbar"
      aria-label="Серия закрепов"
      tabindex="-1"
      onpointerdown={(e) => e.stopPropagation()}
    >
      <Layers size={13} strokeWidth={1.8} />
      <span>Закреплено: {sessionPinnedBoxes.length}</span>
      <span class="hint-sep"></span>
      <span>Выделите ещё область или</span>
      <button type="button" class="banner-done-btn" onclick={() => screenshotClose()}>
        Готово (Esc)
      </button>
    </div>
  {:else if colorToast}
    <div class="hint-pill color-toast" role="status">
      <span class="toast-swatch" style={`background:${colorToast}`}></span>
      <span>Цвет <span class="mono">{colorToast}</span> скопирован</span>
    </div>
  {:else if phase === 'selecting' && !draggingSelection}
    <div class="hint-pill">
      <span>Выделите область</span>
      <span class="hint-sep"></span>
      <kbd>2 пальца</kbd>
      <span>зум / перемещение / меню</span>
      {#if meta?.show_magnifier}
        <span class="hint-sep"></span>
        <kbd>C</kbd>
        <span>цвет</span>
      {/if}
      <span class="hint-sep"></span>
      <kbd>Ctrl+A</kbd>
      <span>весь экран</span>
      <span class="hint-sep"></span>
      <kbd>Esc</kbd>
      <span>закрыть</span>
    </div>
  {/if}

  <div
    class="zoom-pill"
    class:faded={isDrawingOrResizing || draggingSelection}
    role="toolbar"
    aria-label="Масштаб"
    tabindex="-1"
    onpointerdown={(e) => {
      e.preventDefault();
      e.stopPropagation();
    }}
  >
    <button
      type="button"
      class="zoom-btn"
      title="Отдалить (− или колёсико вниз)"
      disabled={zoom <= MIN_ZOOM}
      onclick={() => zoomBy(1 / 1.25, viewportW / 2, viewportH / 2)}
    >
      <ZoomOut size={14} strokeWidth={1.6} />
    </button>
    <button
      type="button"
      class="zoom-pct mono tabular"
      class:zoomed={zoom > 1}
      title={zoom > 1 ? 'Сбросить масштаб до 100% (Ctrl+0) · 2 пальца / Рука / Space — перемещение · Щипок / Alt+2 пальца — зум' : 'Масштаб 100% · Щипок, 2 пальца вверх или колёсико — приблизить'}
      onclick={resetZoom}
    >
      {zoomPercent}%
    </button>
    <button
      type="button"
      class="zoom-btn"
      title="Приблизить (+, щипок или колёсико вверх)"
      disabled={zoom >= MAX_ZOOM}
      onclick={() => zoomBy(1.25, viewportW / 2, viewportH / 2)}
    >
      <ZoomIn size={14} strokeWidth={1.6} />
    </button>
    <span class="zoom-sep"></span>
    <button
      type="button"
      class="zoom-btn"
      class:active={panMode}
      title={zoom > 1 ? 'Режим руки: перемещение холста одним пальцем (или два пальца на тачпаде / Space)' : 'Приблизьте холст, чтобы включить перемещение'}
      disabled={zoom <= MIN_ZOOM}
      onclick={() => {
        panMode = !panMode;
      }}
    >
      <Hand size={13} strokeWidth={1.6} />
    </button>
  </div>

  {#if selection && selection.w > 4 && selection.h > 4}
    <div
      class="dim-pill mono tabular"
      class:draggable={phase === 'annotating'}
      class:faded={draftItem !== null}
      role="presentation"
      style={`left:${dimPillPos.left}px;top:${dimPillPos.top}px`}
      title={phase === 'annotating' ? 'Потяните, чтобы переместить область выделения' : undefined}
      onpointerdown={phase === 'annotating' ? beginMoveSelection : undefined}
    >
      {Math.round(selection.w * scaleX)} × {Math.round(selection.h * scaleY)}
    </div>
  {/if}

  {#if phase === 'selecting' && meta?.show_magnifier && cursor.visible}
    <div
      class="loupe"
      style={`left:${Math.min(viewportW - 124, cursor.x + 18)}px;top:${Math.min(viewportH - 156, cursor.y + 18)}px`}
    >
      <canvas bind:this={loupeEl} width={104} height={104}></canvas>
      <div class="loupe-coords mono tabular">
        {Math.round(worldCursor.x * scaleX)}, {Math.round(worldCursor.y * scaleY)}
      </div>
      <div class="loupe-color mono tabular">
        <span class="loupe-swatch" style={`background:${loupeHex}`}></span>
        <span>{loupeHex}</span>
      </div>
    </div>
  {/if}

  {#if textPrompt}
    {@const isDark = activeColor.toUpperCase() === '#18181B'}
    {@const tPos = worldToScreen(textPrompt.x, textPrompt.y)}
    {@const scaledFont = activeTextFontSize * zoom}
    <div
      class="inline-text-box"
      role="dialog"
      tabindex="-1"
      aria-label="Ввод текста аннотации"
      style={`left:${tPos.x - 7}px;top:${Math.max(4, tPos.y - 29)}px`}
      onpointerdown={(e) => e.stopPropagation()}
    >
      <div
        class="text-box-bar"
        role="presentation"
        onpointerdown={(e) => {
          e.preventDefault();
          e.stopPropagation();
          if (!textPrompt) return;
          const wpt = screenToWorld(e.clientX, e.clientY);
          draggingText = true;
          textDragOffset = { x: wpt.x - textPrompt.x, y: wpt.y - textPrompt.y };
          rootEl?.setPointerCapture(e.pointerId);
        }}
      >
        <span class="text-drag-handle" title="Переместить текст">
          <GripHorizontal size={13} strokeWidth={1.6} />
        </span>
        <span class="text-bar-hint">Enter — готово · Shift+Enter — перенос</span>
        <button
          type="button"
          class="text-mini-btn confirm"
          title="Применить текст (Enter)"
          onpointerdown={(e) => {
            e.preventDefault();
            e.stopPropagation();
          }}
          onclick={commitTextPrompt}
        >
          <Check size={12} strokeWidth={2} />
        </button>
        <button
          type="button"
          class="text-mini-btn cancel"
          title="Отмена (Esc)"
          onpointerdown={(e) => {
            e.preventDefault();
            e.stopPropagation();
          }}
          onclick={() => (textPrompt = null)}
        >
          <X size={12} strokeWidth={2} />
        </button>
      </div>
      <textarea
        bind:this={textInputEl}
        rows={1}
        class="inline-text-input"
        class:light-backing={isDark}
        style={`color:${activeColor};font-size:${scaledFont}px;line-height:${Math.round(activeTextFontSize * 1.28) * zoom}px`}
        bind:value={textPrompt.value}
        placeholder="Введите текст…"
        oninput={(e) => resizeTextArea(e.currentTarget)}
        onkeydown={(e) => {
          e.stopPropagation();
          if (e.key === 'Enter' && (!e.shiftKey || e.ctrlKey || e.metaKey)) {
            e.preventDefault();
            commitTextPrompt();
          } else if (e.key === 'Escape') {
            e.preventDefault();
            textPrompt = null;
          }
        }}
      ></textarea>
    </div>
  {/if}

  {#if phase === 'annotating' && selection}
    <div
      class="toolbar"
      class:faded={isDrawingOrResizing}
      role="toolbar"
      aria-label="Инструменты аннотаций"
      tabindex="-1"
      bind:clientWidth={toolbarWidth}
      bind:clientHeight={toolbarHeight}
      style={`left:${toolbarPos.left}px;top:${toolbarPos.top}px`}
      onpointerdown={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
    >
      <div class="tool-group">
        {#each TOOLS as t (t.id)}
          {@const Icon = t.icon}
          <button
            type="button"
            class="tool-btn"
            class:active={activeTool === t.id}
            aria-pressed={activeTool === t.id}
            title={`${t.label} (${t.shortcut})`}
            onclick={() => selectTool(t.id)}
          >
            <Icon size={15} strokeWidth={1.6} />
          </button>
        {/each}
      </div>

      <span class="divider"></span>

      <div class="tool-group colors">
        {#each CALM_COLORS as c}
          <button
            type="button"
            class="color-dot"
            class:light-swatch={c === '#FFFFFF'}
            class:selected={activeColor.toUpperCase() === c.toUpperCase()}
            style={`background:${c}`}
            aria-label={`Цвет ${c}`}
            title={`Цвет ${c}`}
            onclick={() => {
              activeColor = c;
              textInputEl?.focus();
            }}
          ></button>
        {/each}
      </div>

      <span class="divider"></span>

      <div class="tool-group widths" title="Толщина / размер текста (Shift + колёсико или [ ])">
        {#each STROKE_WIDTHS as w}
          <button
            type="button"
            class="tool-btn width-btn"
            class:active={strokeWidth === w}
            title={`Размер ${w}px (Shift + колёсико или [ ])`}
            onclick={() => {
              strokeWidth = w;
              if (textPrompt && textInputEl) {
                requestAnimationFrame(() => {
                  resizeTextArea(textInputEl);
                  textInputEl?.focus();
                });
              }
            }}
          >
            <span class="width-dot" style={`width:${Math.min(13, w + 3)}px;height:${Math.min(13, w + 3)}px`}></span>
          </button>
        {/each}
      </div>

      <span class="divider"></span>

      <div class="tool-group">
        <button type="button" class="tool-btn" title="Отменить (Ctrl+Z)" disabled={annotations.length === 0} onclick={undo}>
          <Undo2 size={15} strokeWidth={1.6} />
        </button>
        <button type="button" class="tool-btn" title="Повторить (Ctrl+Shift+Z)" disabled={redoStack.length === 0} onclick={redo}>
          <Redo2 size={15} strokeWidth={1.6} />
        </button>
        <button type="button" class="tool-btn" title="Очистить все аннотации" disabled={annotations.length === 0 && !textPrompt} onclick={clearAnnotations}>
          <Trash2 size={14} strokeWidth={1.6} />
        </button>
        <button type="button" class="tool-btn" title="Выделить область заново" onclick={restartSelection}>
          <Crop size={14} strokeWidth={1.6} />
        </button>
      </div>

      <span class="divider"></span>

      <div class="tool-group actions">
        {#if isPinEditMode}
          <button type="button" class="tool-btn" title="Копировать в буфер (Ctrl+C)" onclick={handleCopy}>
            <Copy size={14} strokeWidth={1.6} />
          </button>
          <button type="button" class="tool-btn" title={`Сохранить ${(meta?.image_format ?? 'png').toUpperCase()} (Ctrl+S)`} onclick={handleSave}>
            <Save size={15} strokeWidth={1.6} />
          </button>
          <button type="button" class="tool-btn primary" title="Сохранить изменения в закреп (Enter)" onclick={handleSaveEditedPin}>
            <Check size={14} strokeWidth={2} />
            <span>Сохранить закреп</span>
          </button>
        {:else}
          <button
            type="button"
            class="tool-btn"
            title="Закрепить поверх всех окон (Shift+клик — закрепить и выбрать ещё)"
            onclick={(e) => handlePin(e.shiftKey ? 'pin_more' : 'pin_close')}
          >
            <Pin size={15} strokeWidth={1.6} />
          </button>
          <button
            type="button"
            class="tool-btn"
            title="Закрепить и выделить ещё область (несколько закрепов за раз)"
            onclick={() => handlePin('pin_more')}
          >
            <Layers size={15} strokeWidth={1.6} />
          </button>
          <button type="button" class="tool-btn" title={`Сохранить ${(meta?.image_format ?? 'png').toUpperCase()} (Ctrl+S)`} onclick={handleSave}>
            <Save size={15} strokeWidth={1.6} />
          </button>
          <button type="button" class="tool-btn primary" title="Копировать в буфер (Enter / Ctrl+C)" onclick={handleCopy}>
            <Copy size={14} strokeWidth={1.6} />
            <span>Копировать</span>
          </button>
        {/if}
        <button type="button" class="tool-btn close-btn" title="Закрыть (Esc)" onclick={() => screenshotClose()}>
          <X size={15} strokeWidth={1.7} />
        </button>
      </div>
    </div>
  {/if}

  <PinFolderDock
    {pins}
    open={folderOpen}
    {dropArmed}
    {dropHint}
    {folderMotion}
    hidden={draftItem !== null || draggingSelection || (activeResize !== null && activeResize !== 'move')}
    editingPinId={meta?.edit_pin_id ?? null}
    onhoverchange={(hovered) => {
      if (!draggingPin?.moved) folderOpen = hovered;
    }}
    onstartdragpin={startDragPinFromFolder}
    onshowpin={handleShowPinDirect}
    ontuckpin={handleTuckPinDirect}
    oncopy={handleCopyPin}
    ondelete={handleDeletePin}
    onshowall={handleShowAllPins}
    ontuckall={handleTuckAllPins}
  />

  {#if draggingPin && draggingPin.moved}
    <div
      class="drag-pin-ghost"
      class:tucking={draggingPin.x <= EDGE_DROP_PX}
      style={`left:${draggingPin.x - draggingPin.w / 2}px;top:${draggingPin.y - draggingPin.h / 2}px;width:${draggingPin.w}px;height:${draggingPin.h}px`}
    >
      <img src={draggingPin.src} alt="" draggable="false" />
      <span class="drag-pin-caption">
        {draggingPin.x <= EDGE_DROP_PX ? 'В папочку' : 'Отпустите — закрепить здесь'}
      </span>
    </div>
  {/if}

  {#if flyGhost}
    {#key flyGhost.id}
      <div
        class="fly-ghost"
        class:fly-in={flyGhost.mode === 'in'}
        class:fly-out={flyGhost.mode === 'out'}
        style={`--fx:${flyGhost.fromX}px;--fy:${flyGhost.fromY}px;--fw:${flyGhost.fromW}px;--fh:${flyGhost.fromH}px;--tx:${flyGhost.toX}px;--ty:${flyGhost.toY}px;--tw:${flyGhost.toW}px;--th:${flyGhost.toH}px`}
      >
        <img src={flyGhost.src} alt="" draggable="false" />
      </div>
    {/key}
  {/if}
  {#if contextMenu}
    <div
      class="ctx-menu"
      role="menu"
      tabindex="-1"
      style={`left:${contextMenu.x}px;top:${contextMenu.y}px`}
      onpointerdown={(e) => e.stopPropagation()}
    >
      {#if phase === 'annotating' && selection}
        {#if isPinEditMode}
          <button
            type="button"
            class="ctx-item primary"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              void handleSaveEditedPin();
            }}
          >
            <Check size={13} strokeWidth={2} />
            <span>Сохранить закреп</span>
            <kbd>Enter</kbd>
          </button>
        {:else}
          <button
            type="button"
            class="ctx-item primary"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              void handleCopy();
            }}
          >
            <Copy size={13} strokeWidth={1.7} />
            <span>Копировать</span>
            <kbd>Enter</kbd>
          </button>
          <button
            type="button"
            class="ctx-item"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              void handleSave();
            }}
          >
            <Save size={13} strokeWidth={1.7} />
            <span>Сохранить в файл</span>
            <kbd>Ctrl+S</kbd>
          </button>
          <button
            type="button"
            class="ctx-item"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              void handlePin('pin_close');
            }}
          >
            <Pin size={13} strokeWidth={1.7} />
            <span>Закрепить на экране</span>
          </button>
          <button
            type="button"
            class="ctx-item"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              void handlePin('pin_more');
            }}
          >
            <Layers size={13} strokeWidth={1.7} />
            <span>Закрепить и выделить ещё</span>
          </button>
        {/if}

        <div class="ctx-sep"></div>

        {#if annotations.length > 0}
          <button
            type="button"
            class="ctx-item"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              undo();
            }}
          >
            <Undo2 size={13} strokeWidth={1.7} />
            <span>Отменить штрих</span>
            <kbd>Ctrl+Z</kbd>
          </button>
        {/if}
        {#if zoom > 1}
          <button
            type="button"
            class="ctx-item"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              resetZoom();
            }}
          >
            <ZoomOut size={13} strokeWidth={1.7} />
            <span>Сбросить масштаб (100%)</span>
          </button>
        {/if}
        {#if !isPinEditMode}
          <button
            type="button"
            class="ctx-item"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              restartSelection();
            }}
          >
            <Crop size={13} strokeWidth={1.7} />
            <span>Выделить заново</span>
          </button>
        {/if}
      {:else}
        {#if meta?.show_magnifier}
          <button
            type="button"
            class="ctx-item"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              void copyLoupeColor();
            }}
          >
            <span class="ctx-swatch" style={`background:${loupeHex}`}></span>
            <span>Скопировать цвет <span class="mono">{loupeHex}</span></span>
            <kbd>C</kbd>
          </button>
        {/if}
        <button
          type="button"
          class="ctx-item"
          role="menuitem"
          onclick={() => {
            contextMenu = null;
            selection = { x: 0, y: 0, w: viewportW, h: viewportH };
            phase = 'annotating';
            redraw();
          }}
        >
          <Crop size={13} strokeWidth={1.7} />
          <span>Выделить весь экран</span>
          <kbd>Ctrl+A</kbd>
        </button>
        {#if zoom > 1}
          <button
            type="button"
            class="ctx-item"
            role="menuitem"
            onclick={() => {
              contextMenu = null;
              resetZoom();
            }}
          >
            <ZoomOut size={13} strokeWidth={1.7} />
            <span>Сбросить масштаб (100%)</span>
          </button>
        {/if}
        <button
          type="button"
          class="ctx-item"
          role="menuitem"
          onclick={() => {
            contextMenu = null;
            folderOpen = true;
          }}
        >
          <Pin size={13} strokeWidth={1.7} />
          <span>Папочка закрепов ({pins.length})</span>
        </button>
        <div class="ctx-sep"></div>
      {/if}

      <button
        type="button"
        class="ctx-item danger"
        role="menuitem"
        onclick={() => {
          contextMenu = null;
          void screenshotClose();
        }}
      >
        <X size={13} strokeWidth={1.8} />
        <span>Закрыть</span>
        <kbd>Esc</kbd>
      </button>
    </div>
  {/if}
</div>

<style>
  :global(html),
  :global(body) {
    touch-action: none;
    overscroll-behavior: none;
  }

  .overlay-root {
    position: fixed;
    inset: 0;
    user-select: none;
    overflow: hidden;
    touch-action: none;
    overscroll-behavior: none;
  }

  .stage {
    display: block;
    width: 100%;
    height: 100%;
    touch-action: none;
    image-rendering: -webkit-optimize-contrast;
    image-rendering: crisp-edges;
  }

  .ctx-menu {
    position: fixed;
    z-index: 60;
    min-width: 216px;
    padding: 5px;
    border-radius: 10px;
    background: rgba(20, 20, 26, 0.96);
    backdrop-filter: blur(14px);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.5);
    display: flex;
    flex-direction: column;
    gap: 1px;
    cursor: default;
  }

  .ctx-item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 7px 9px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: #e4e4e7;
    font-size: 12px;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
    transition: background-color 90ms ease, color 90ms ease;
  }

  .ctx-item:hover {
    background: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  .ctx-item.primary {
    color: #93c5fd;
  }

  .ctx-item.primary:hover {
    background: rgba(59, 130, 246, 0.24);
    color: #dbeafe;
  }

  .ctx-item.danger:hover {
    background: rgba(220, 38, 38, 0.24);
    color: #fecaca;
  }

  .ctx-item kbd {
    margin-left: auto;
    padding: 1px 5px;
    border-radius: 4px;
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.12);
    font-family: var(--font-mono, monospace);
    font-size: 10px;
    color: #a1a1aa;
  }

  .ctx-sep {
    height: 1px;
    margin: 4px 6px;
    background: rgba(255, 255, 255, 0.1);
  }

  .ctx-swatch {
    width: 12px;
    height: 12px;
    border-radius: 3px;
    border: 1px solid rgba(255, 255, 255, 0.35);
    flex-shrink: 0;
  }

  .hint-pill {
    position: fixed;
    top: 18px;
    left: 50%;
    transform: translateX(-50%);
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 7px 14px;
    border-radius: 999px;
    background: rgba(20, 20, 25, 0.88);
    backdrop-filter: blur(12px);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.36);
    color: #e4e4e7;
    font-size: 12px;
    font-weight: 500;
    pointer-events: none;
    white-space: nowrap;
  }

  .hint-pill kbd {
    padding: 1px 6px;
    border-radius: 4px;
    background: rgba(255, 255, 255, 0.1);
    border: 1px solid rgba(255, 255, 255, 0.16);
    font-family: var(--font-mono, monospace);
    font-size: 11px;
    color: #ffffff;
  }

  .hint-sep {
    width: 3px;
    height: 3px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.32);
  }

  .zoom-pill {
    position: fixed;
    top: 14px;
    right: 14px;
    z-index: 25;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 3px 4px;
    border-radius: 8px;
    background: rgba(22, 22, 27, 0.9);
    backdrop-filter: blur(12px);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.36);
    cursor: default;
    transition: opacity 120ms ease;
  }

  .zoom-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: #d4d4d8;
    cursor: pointer;
    transition: background-color 110ms ease, color 110ms ease;
  }

  .zoom-btn:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .zoom-btn:disabled {
    opacity: 0.32;
    cursor: not-allowed;
  }

  .zoom-btn.active {
    background: rgba(59, 130, 246, 0.28);
    color: #93c5fd;
  }

  .zoom-sep {
    width: 1px;
    height: 14px;
    margin: 0 2px;
    background: rgba(255, 255, 255, 0.12);
  }

  .color-toast {
    border-color: rgba(96, 165, 250, 0.42);
  }

  .toast-swatch {
    width: 11px;
    height: 11px;
    border-radius: 3px;
    border: 1px solid rgba(255, 255, 255, 0.38);
    flex-shrink: 0;
  }

  .zoom-pct {
    height: 24px;
    min-width: 44px;
    padding: 0 6px;
    border: 1px solid transparent;
    border-radius: 5px;
    background: transparent;
    color: #e4e4e7;
    font-size: 11px;
    font-weight: 600;
    cursor: pointer;
    transition: background-color 110ms ease, color 110ms ease, border-color 110ms ease;
  }

  .zoom-pct:hover {
    background: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  .zoom-pct.zoomed {
    background: rgba(59, 130, 246, 0.22);
    border-color: rgba(96, 165, 250, 0.35);
    color: #60a5fa;
  }

  .dim-pill {
    position: fixed;
    padding: 3px 8px;
    border-radius: 6px;
    background: rgba(20, 20, 25, 0.9);
    backdrop-filter: blur(8px);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 4px 12px rgba(0, 0, 0, 0.28);
    color: #f4f4f5;
    font-size: 11px;
    font-weight: 500;
    pointer-events: none;
    transition: opacity 120ms ease;
  }

  .dim-pill.draggable {
    pointer-events: auto;
    cursor: move;
  }

  .dim-pill.draggable:hover {
    border-color: rgba(79, 139, 255, 0.65);
    background: rgba(28, 28, 35, 0.96);
  }

  .loupe {
    position: fixed;
    border-radius: 8px;
    overflow: hidden;
    border: 1px solid rgba(255, 255, 255, 0.24);
    background: #18181b;
    pointer-events: none;
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.42);
  }

  .loupe canvas {
    display: block;
  }

  .loupe-coords {
    padding: 3px 6px 2px;
    font-size: 10px;
    color: #a1a1aa;
    text-align: center;
    border-top: 1px solid rgba(255, 255, 255, 0.1);
  }

  .loupe-color {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    padding: 2px 6px 4px;
    font-size: 10px;
    color: #e4e4e7;
  }

  .loupe-swatch {
    width: 9px;
    height: 9px;
    border-radius: 2px;
    border: 1px solid rgba(255, 255, 255, 0.35);
    flex-shrink: 0;
  }

  .inline-text-box {
    position: fixed;
    z-index: 30;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    cursor: default;
  }

  .text-box-bar {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 22px;
    padding: 0 5px 0 6px;
    margin-bottom: 2px;
    border-radius: 6px;
    background: rgba(20, 20, 25, 0.92);
    backdrop-filter: blur(10px);
    border: 1px solid rgba(255, 255, 255, 0.16);
    box-shadow: 0 4px 12px rgba(0, 0, 0, 0.35);
    color: #a1a1aa;
    cursor: grab;
  }

  .text-box-bar:active {
    cursor: grabbing;
  }

  .text-drag-handle {
    display: inline-flex;
    align-items: center;
    color: #d4d4d8;
  }

  .text-bar-hint {
    font-size: 10px;
    color: #a1a1aa;
    white-space: nowrap;
    padding-right: 2px;
  }

  .text-mini-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: #d4d4d8;
    cursor: pointer;
    transition: background-color 100ms ease, color 100ms ease;
  }

  .text-mini-btn.confirm:hover {
    background: rgba(34, 197, 94, 0.25);
    color: #4ade80;
  }

  .text-mini-btn.cancel:hover {
    background: rgba(239, 68, 68, 0.25);
    color: #f87171;
  }

  .inline-text-input {
    display: block;
    min-width: 150px;
    min-height: 28px;
    padding: 4px 6px;
    margin: 0;
    background: rgba(16, 16, 20, 0.62);
    backdrop-filter: blur(4px);
    border: 1.5px solid #4f8bff;
    border-radius: 6px;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.32), 0 0 0 2px rgba(79, 139, 255, 0.2);
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI Variable", "Segoe UI", sans-serif;
    font-weight: 600;
    resize: none;
    overflow: hidden;
    outline: none;
    white-space: pre;
    user-select: text;
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.65);
  }

  .inline-text-input::placeholder {
    color: rgba(255, 255, 255, 0.45);
    font-weight: 500;
  }

  .inline-text-input.light-backing {
    background: rgba(255, 255, 255, 0.78);
    text-shadow: 0 1px 1px rgba(255, 255, 255, 0.6);
  }

  .inline-text-input.light-backing::placeholder {
    color: rgba(24, 24, 27, 0.45);
  }

  .toolbar {
    position: fixed;
    z-index: 20;
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    padding: 5px 7px;
    border-radius: 10px;
    background: rgba(22, 22, 27, 0.94);
    backdrop-filter: blur(14px);
    border: 1px solid rgba(255, 255, 255, 0.13);
    box-shadow:
      0 10px 30px rgba(0, 0, 0, 0.45),
      inset 0 1px 0 rgba(255, 255, 255, 0.06);
    cursor: default;
    max-width: calc(100vw - 16px);
    transition: opacity 120ms ease;
  }

  .faded {
    opacity: 0.22;
    pointer-events: none;
  }

  .tool-group {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }

  .colors {
    gap: 5px;
    padding: 0 3px;
  }

  .widths {
    gap: 1px;
  }

  .divider {
    width: 1px;
    height: 18px;
    background: rgba(255, 255, 255, 0.12);
    margin: 0 2px;
  }

  .tool-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    height: 28px;
    min-width: 28px;
    padding: 0 5px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: #d4d4d8;
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color 110ms cubic-bezier(0.2, 0, 0, 1),
      color 110ms ease,
      border-color 110ms ease;
  }

  .tool-btn:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  .tool-btn.active {
    background: rgba(59, 130, 246, 0.22);
    border-color: rgba(96, 165, 250, 0.35);
    color: #60a5fa;
  }

  .tool-btn.width-btn {
    min-width: 24px;
    padding: 0 3px;
  }

  .tool-btn.primary {
    background: #2563eb;
    border-color: rgba(255, 255, 255, 0.12);
    color: #ffffff;
    padding: 0 10px;
    font-weight: 600;
  }

  .tool-btn.primary:hover {
    background: #1d4ed8;
  }

  .tool-btn.close-btn:hover {
    background: rgba(239, 68, 68, 0.2);
    color: #f87171;
  }

  .tool-btn:disabled {
    opacity: 0.32;
    cursor: not-allowed;
  }

  .color-dot {
    width: 15px;
    height: 15px;
    border-radius: 999px;
    border: 1.5px solid rgba(255, 255, 255, 0.22);
    padding: 0;
    cursor: pointer;
    transition: transform 110ms ease, outline-color 110ms ease;
  }

  .color-dot.light-swatch {
    border-color: rgba(24, 24, 27, 0.45);
  }

  .color-dot:hover {
    transform: scale(1.16);
  }

  .color-dot.selected {
    outline: 2px solid #60a5fa;
    outline-offset: 2px;
    transform: scale(1.06);
  }

  .width-dot {
    border-radius: 999px;
    background: currentColor;
  }

  .edit-banner {
    border-color: rgba(96, 165, 250, 0.45);
    color: #dbeafe;
  }

  .multi-pin-banner {
    border-color: rgba(96, 165, 250, 0.5);
    color: #dbeafe;
    pointer-events: auto;
    z-index: 25;
  }

  .banner-done-btn {
    padding: 2px 9px;
    border-radius: 999px;
    border: 1px solid rgba(96, 165, 250, 0.45);
    background: rgba(37, 99, 235, 0.85);
    color: #ffffff;
    font-size: 11px;
    font-weight: 600;
    cursor: pointer;
    transition: background-color 110ms ease;
  }

  .banner-done-btn:hover {
    background: #1d4ed8;
  }

  .drag-pin-ghost {
    position: fixed;
    z-index: 45;
    border-radius: 10px;
    overflow: hidden;
    border: 2px solid #60a5fa;
    box-shadow:
      0 18px 46px rgba(0, 0, 0, 0.55),
      0 0 0 1px rgba(255, 255, 255, 0.25);
    pointer-events: none;
    transition: opacity 120ms ease, transform 120ms ease, border-color 120ms ease;
  }

  .drag-pin-ghost.tucking {
    opacity: 0.62;
    transform: scale(0.72) rotate(-6deg);
    border-color: #93c5fd;
  }

  .drag-pin-ghost img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .drag-pin-caption {
    position: absolute;
    left: 50%;
    bottom: 8px;
    transform: translateX(-50%);
    padding: 3px 9px;
    border-radius: 999px;
    background: rgba(15, 16, 22, 0.88);
    border: 1px solid rgba(255, 255, 255, 0.16);
    color: #f4f4f5;
    font-size: 10.5px;
    font-weight: 600;
    white-space: nowrap;
  }

  .fly-ghost {
    position: fixed;
    left: 0;
    top: 0;
    z-index: 40;
    border-radius: 8px;
    overflow: hidden;
    border: 2px solid #60a5fa;
    box-shadow:
      0 14px 36px rgba(37, 99, 235, 0.45),
      0 0 0 1px rgba(255, 255, 255, 0.25);
    pointer-events: none;
    will-change: transform, width, height, opacity;
  }

  .fly-ghost img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .fly-ghost.fly-in {
    animation: pinFlyIn 360ms cubic-bezier(0.32, 0, 0.2, 1) forwards;
  }

  .fly-ghost.fly-out {
    animation: pinFlyOut 350ms cubic-bezier(0.22, 1, 0.36, 1) forwards;
  }

  @keyframes pinFlyIn {
    0% {
      transform: translate3d(var(--fx), var(--fy), 0) rotate(0deg) scale(1);
      width: var(--fw);
      height: var(--fh);
      opacity: 0.96;
    }
    55% {
      opacity: 0.92;
    }
    100% {
      transform: translate3d(var(--tx), var(--ty), 0) rotate(-9deg) scale(0.76);
      width: var(--tw);
      height: var(--th);
      opacity: 0;
    }
  }

  @keyframes pinFlyOut {
    0% {
      transform: translate3d(var(--fx), var(--fy), 0) rotate(-8deg) scale(0.75);
      width: var(--fw);
      height: var(--fh);
      opacity: 0.25;
    }
    55% {
      opacity: 0.98;
    }
    100% {
      transform: translate3d(var(--tx), var(--ty), 0) rotate(0deg) scale(1);
      width: var(--tw);
      height: var(--th);
      opacity: 0;
    }
  }
</style>
