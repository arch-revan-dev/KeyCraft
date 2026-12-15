<script lang="ts">
  import { Pin, Copy, Trash2, Eye, EyeOff, Check, Folder, FolderOpen } from 'lucide-svelte';
  import { getPinThumbnailUrl } from '../lib/ipc';
  import type { PinSummary } from '../lib/types';

  interface Props {
    pins: PinSummary[];
    open: boolean;
    dropArmed: boolean;
    dropHint?: string;
    folderMotion: 'idle' | 'catching' | 'bouncing' | 'pulling';
    hidden?: boolean;
    editingPinId?: number | null;
    onhoverchange: (hovered: boolean) => void;
    onstartdragpin: (pin: PinSummary, e: PointerEvent) => void;
    onshowpin: (pin: PinSummary) => void;
    ontuckpin: (pin: PinSummary) => void;
    oncopy: (pin: PinSummary) => void;
    ondelete: (pin: PinSummary) => void;
    onshowall: () => void;
    ontuckall: () => void;
  }

  let {
    pins,
    open,
    dropArmed,
    dropHint = 'Отпустите — в папочку',
    folderMotion,
    hidden = false,
    editingPinId = null,
    onhoverchange,
    onstartdragpin,
    onshowpin,
    ontuckpin,
    oncopy,
    ondelete,
    onshowall,
    ontuckall,
  }: Props = $props();

  let copiedId = $state<number | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | null = null;
  let leaveTimer: ReturnType<typeof setTimeout> | null = null;

  const activeOnScreenCount = $derived(pins.filter((p) => p.pinned_on_screen).length);
  const peekPins = $derived(pins.slice(0, 3));

  $effect(() => {
    return () => {
      if (copyTimer !== null) clearTimeout(copyTimer);
      if (leaveTimer !== null) clearTimeout(leaveTimer);
    };
  });

  function handleEnter() {
    if (leaveTimer !== null) {
      clearTimeout(leaveTimer);
      leaveTimer = null;
    }
    onhoverchange(true);
  }

  function handleLeave() {
    if (leaveTimer !== null) clearTimeout(leaveTimer);
    leaveTimer = setTimeout(() => {
      leaveTimer = null;
      onhoverchange(false);
    }, 260);
  }

  function handleCopyClick(pin: PinSummary, e: MouseEvent) {
    e.stopPropagation();
    oncopy(pin);
    copiedId = pin.id;
    if (copyTimer !== null) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copiedId = null;
    }, 1100);
  }
</script>

<div
  class="edge-dock"
  class:hidden={hidden && !open && !dropArmed}
  class:open
  class:armed={dropArmed}
  class:bouncing={folderMotion === 'bouncing'}
  role="region"
  aria-label="Папочка закреплённых скриншотов"
  onpointerenter={handleEnter}
  onpointerleave={handleLeave}
  onpointerdown={(e) => e.stopPropagation()}
  onwheel={(e) => e.stopPropagation()}
>
  {#if dropArmed}
    <div class="drop-zone-pill" role="status">
      <div class="drop-zone-icon">
        <FolderOpen size={24} strokeWidth={1.7} />
      </div>
      <span class="drop-zone-label">{dropHint}</span>
    </div>
  {:else if open}
    <div class="pin-shelf" role="dialog" tabindex="-1" aria-label="Папочка закрепов">
      <div class="shelf-header">
        <div class="shelf-title-wrap">
          <FolderOpen size={14} strokeWidth={1.7} />
          <span class="shelf-title">Закрепы</span>
          <span class="shelf-count mono tabular">{pins.length}</span>
        </div>
        <div class="shelf-hdr-actions">
          {#if pins.length > activeOnScreenCount}
            <button
              type="button"
              class="shelf-hdr-btn"
              title="Показать все закрепы на экране"
              onclick={onshowall}
            >
              <Eye size={13} strokeWidth={1.6} />
            </button>
          {/if}
          {#if activeOnScreenCount > 0}
            <button
              type="button"
              class="shelf-hdr-btn"
              title="Свернуть все закрепы в папочку"
              onclick={ontuckall}
            >
              <EyeOff size={13} strokeWidth={1.6} />
            </button>
          {/if}
        </div>
      </div>

      {#if pins.length === 0}
        <div class="shelf-empty">
          <div class="empty-icon">
            <Pin size={18} strokeWidth={1.5} />
          </div>
          <div class="empty-text">
            Перетащите выделение сюда или нажмите «Закрепить»
          </div>
        </div>
      {:else}
        <div class="shelf-tip">Перетащите на экран · Клик — править</div>
        <div class="shelf-list">
          {#each pins as pin, idx (pin.id)}
            <div
              class="pin-tile"
              class:live={pin.pinned_on_screen}
              class:editing={editingPinId === pin.id}
              style={`--stagger:${Math.min(idx, 6) * 24}ms`}
              role="button"
              tabindex="0"
              aria-label={`Закреп ${pin.id}: перетащите на экран или нажмите для редактирования`}
              onpointerdown={(e) => {
                if (e.button !== 0) return;
                onstartdragpin(pin, e);
              }}
              onkeydown={(e) => {
                if (e.key === 'Enter') {
                  onstartdragpin(pin, new PointerEvent('pointerdown', { button: 0 }));
                }
              }}
            >
              <img
                src={getPinThumbnailUrl(pin)}
                alt={`Закреп #${pin.id}`}
                class="tile-img"
                draggable="false"
              />

              <div class="tile-top-bar">
                {#if pin.pinned_on_screen}
                  <button
                    type="button"
                    class="live-pill"
                    title="На экране — нажмите, чтобы убрать в папочку"
                    onpointerdown={(e) => e.stopPropagation()}
                    onclick={(e) => {
                      e.stopPropagation();
                      ontuckpin(pin);
                    }}
                  >
                    <span class="live-dot"></span>
                    <span>На экране</span>
                  </button>
                {:else}
                  <button
                    type="button"
                    class="tucked-pill"
                    title="Нажмите, чтобы показать на экране (можно выбрать несколько)"
                    onpointerdown={(e) => e.stopPropagation()}
                    onclick={(e) => {
                      e.stopPropagation();
                      onshowpin(pin);
                    }}
                  >
                    <Pin size={9} strokeWidth={2} />
                    <span class="mono tabular">{pin.width}×{pin.height}</span>
                  </button>
                {/if}

                <div class="tile-micro-actions">
                  <button
                    type="button"
                    class="micro-btn"
                    class:copied={copiedId === pin.id}
                    title="Копировать"
                    onpointerdown={(e) => e.stopPropagation()}
                    onclick={(e) => handleCopyClick(pin, e)}
                  >
                    {#if copiedId === pin.id}
                      <Check size={11} strokeWidth={2.2} />
                    {:else}
                      <Copy size={11} strokeWidth={1.8} />
                    {/if}
                  </button>
                  <button
                    type="button"
                    class="micro-btn danger"
                    title="Удалить навсегда"
                    onpointerdown={(e) => e.stopPropagation()}
                    onclick={(e) => {
                      e.stopPropagation();
                      ondelete(pin);
                    }}
                  >
                    <Trash2 size={11} strokeWidth={1.8} />
                  </button>
                </div>
              </div>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  {:else}
    <!-- Ultra-slim unobtrusive edge handle flush against left screen edge -->
    <button
      type="button"
      class="edge-handle"
      class:has-pins={pins.length > 0}
      class:live={activeOnScreenCount > 0}
      aria-label={pins.length > 0 ? `Открыть папочку закрепов (${pins.length})` : 'Открыть папочку закрепов'}
      title={pins.length > 0 ? `Закрепы (${pins.length}) — наведите или нажмите, чтобы открыть` : 'Папочка закрепов — наведите, нажмите или перетащите сюда'}
      onclick={(e) => {
        e.stopPropagation();
        handleEnter();
      }}
    >
      <span class="handle-bar"></span>
      <span class="handle-icon">
        <Folder size={11} strokeWidth={1.8} />
      </span>
      {#if peekPins.length > 0}
        <span class="handle-count mono tabular">{pins.length}</span>
      {/if}
    </button>
  {/if}
</div>

<style>
  .edge-dock {
    position: fixed;
    left: 0;
    top: 50%;
    transform: translateY(-50%);
    z-index: 28;
    display: flex;
    align-items: center;
    transition: opacity 140ms ease;
  }

  .edge-dock.hidden {
    opacity: 0;
    pointer-events: none;
  }

  .edge-dock.bouncing .edge-handle,
  .edge-dock.bouncing .pin-shelf {
    animation: dockBounce 380ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  @keyframes dockBounce {
    0% {
      transform: scale(1.06);
    }
    40% {
      transform: scale(0.95);
    }
    75% {
      transform: scale(1.03);
    }
    100% {
      transform: scale(1);
    }
  }

  /* Collapsed 18px ultra-slim edge tab */
  .edge-handle {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    width: 20px;
    min-height: 64px;
    padding: 8px 2px;
    border-radius: 0 11px 11px 0;
    background: rgba(18, 19, 25, 0.74);
    backdrop-filter: blur(10px);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-left: none;
    box-shadow: 2px 4px 16px rgba(0, 0, 0, 0.32);
    color: #9ca3af;
    cursor: pointer;
    transition:
      width 160ms ease,
      background-color 160ms ease,
      color 160ms ease,
      border-color 160ms ease;
  }

  .edge-handle.has-pins {
    color: #93c5fd;
    border-color: rgba(96, 165, 250, 0.28);
  }

  .edge-handle.live {
    background: rgba(24, 34, 58, 0.86);
    border-color: rgba(96, 165, 250, 0.45);
  }

  .handle-bar {
    width: 3px;
    height: 16px;
    border-radius: 999px;
    background: currentColor;
    opacity: 0.65;
  }

  .handle-icon {
    display: inline-flex;
    opacity: 0.9;
  }

  .handle-count {
    font-size: 9.5px;
    font-weight: 700;
    line-height: 1;
    color: #e4e4e7;
  }

  /* Glowing Drop Target when dragging selection or pin to left edge */
  .drop-zone-pill {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    width: 88px;
    min-height: 164px;
    padding: 14px 8px;
    border-radius: 0 16px 16px 0;
    background: linear-gradient(160deg, rgba(37, 99, 235, 0.94) 0%, rgba(29, 78, 216, 0.96) 100%);
    border: 1.5px solid rgba(191, 219, 254, 0.72);
    border-left: none;
    box-shadow:
      6px 0 32px rgba(37, 99, 235, 0.52),
      inset 0 1px 0 rgba(255, 255, 255, 0.35);
    color: #ffffff;
    text-align: center;
    animation: dropZoneIn 160ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  @keyframes dropZoneIn {
    from {
      opacity: 0;
      transform: translateX(-18px) scale(0.95);
    }
    to {
      opacity: 1;
      transform: translateX(0) scale(1);
    }
  }

  .drop-zone-icon {
    display: inline-flex;
    filter: drop-shadow(0 2px 6px rgba(0, 0, 0, 0.3));
  }

  .drop-zone-label {
    font-size: 11px;
    font-weight: 600;
    line-height: 1.25;
  }

  .edge-dock.open {
    padding-left: 8px;
  }

  /* Hover-Expanded Sleek Pin Shelf */
  .pin-shelf {
    width: 236px;
    max-height: min(68vh, 540px);
    display: flex;
    flex-direction: column;
    border-radius: 14px;
    background: rgba(17, 18, 24, 0.94);
    backdrop-filter: blur(18px);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow:
      0 18px 46px rgba(0, 0, 0, 0.56),
      inset 0 1px 0 rgba(255, 255, 255, 0.08);
    overflow: hidden;
    transform-origin: left center;
    animation: shelfSlideIn 190ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  @keyframes shelfSlideIn {
    from {
      opacity: 0;
      transform: translateX(-14px) scale(0.96);
    }
    to {
      opacity: 1;
      transform: translateX(0) scale(1);
    }
  }

  .shelf-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 9px 10px 8px 12px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
  }

  .shelf-title-wrap {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: #60a5fa;
  }

  .shelf-title {
    font-size: 12px;
    font-weight: 600;
    color: #f4f4f5;
  }

  .shelf-count {
    font-size: 10px;
    color: #a1a1aa;
    background: rgba(255, 255, 255, 0.07);
    padding: 1px 6px;
    border-radius: 999px;
  }

  .shelf-hdr-actions {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }

  .shelf-hdr-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: #a1a1aa;
    cursor: pointer;
    transition: background-color 110ms ease, color 110ms ease;
  }

  .shelf-hdr-btn:hover {
    background: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .shelf-tip {
    padding: 5px 10px 0 10px;
    font-size: 10px;
    color: #71717a;
    text-align: center;
  }

  .shelf-empty {
    padding: 20px 14px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    text-align: center;
    color: #71717a;
  }

  .empty-icon {
    width: 34px;
    height: 34px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.05);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: #60a5fa;
  }

  .empty-text {
    font-size: 11px;
    line-height: 1.4;
    color: #9ca3af;
  }

  .shelf-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px 9px 10px 9px;
    overflow-y: auto;
  }

  .pin-tile {
    position: relative;
    height: 106px;
    border-radius: 9px;
    overflow: hidden;
    background: #121216;
    border: 1px solid rgba(255, 255, 255, 0.12);
    cursor: grab;
    transition:
      transform 160ms cubic-bezier(0.22, 1, 0.36, 1),
      border-color 140ms ease,
      box-shadow 160ms ease;
    animation: tileIn 200ms cubic-bezier(0.22, 1, 0.36, 1) backwards;
    animation-delay: var(--stagger, 0ms);
  }

  @keyframes tileIn {
    from {
      opacity: 0;
      transform: translateX(-8px) scale(0.96);
    }
    to {
      opacity: 1;
      transform: translateX(0) scale(1);
    }
  }

  .pin-tile:hover {
    transform: translateY(-2px);
    border-color: rgba(96, 165, 250, 0.65);
    box-shadow: 0 8px 20px rgba(0, 0, 0, 0.45);
  }

  .pin-tile:active {
    cursor: grabbing;
    transform: scale(0.98);
  }

  .pin-tile.live {
    border-color: rgba(59, 130, 246, 0.55);
  }

  .pin-tile.editing {
    border-color: #60a5fa;
    box-shadow: 0 0 0 1.5px rgba(96, 165, 250, 0.4);
  }

  .tile-img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    pointer-events: none;
  }

  .tile-top-bar {
    position: absolute;
    inset: 0;
    padding: 5px 6px;
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    background: linear-gradient(180deg, rgba(10, 10, 14, 0.65) 0%, transparent 45%);
    pointer-events: none;
  }

  .tucked-pill {
    pointer-events: auto;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 999px;
    background: rgba(15, 15, 20, 0.78);
    color: rgba(244, 244, 245, 0.86);
    font-size: 9.5px;
    cursor: pointer;
    transition: background-color 110ms ease, border-color 110ms ease, color 110ms ease;
  }

  .tucked-pill:hover {
    background: rgba(37, 99, 235, 0.88);
    border-color: rgba(147, 197, 253, 0.65);
    color: #ffffff;
  }

  .live-pill {
    pointer-events: auto;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    border: 1px solid rgba(96, 165, 250, 0.45);
    border-radius: 999px;
    background: rgba(23, 37, 84, 0.88);
    color: #93c5fd;
    font-size: 9.5px;
    font-weight: 600;
    cursor: pointer;
    transition: background-color 110ms ease;
  }

  .live-pill:hover {
    background: rgba(30, 64, 175, 0.96);
    color: #ffffff;
  }

  .live-dot {
    width: 5px;
    height: 5px;
    border-radius: 999px;
    background: #60a5fa;
    box-shadow: 0 0 6px #60a5fa;
  }

  .tile-micro-actions {
    pointer-events: auto;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    opacity: 0;
    transition: opacity 120ms ease;
  }

  .pin-tile:hover .tile-micro-actions {
    opacity: 1;
  }

  .micro-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    padding: 0;
    border: none;
    border-radius: 5px;
    background: rgba(15, 15, 20, 0.82);
    color: #e4e4e7;
    cursor: pointer;
    transition: background-color 110ms ease, color 110ms ease;
  }

  .micro-btn:hover {
    background: rgba(37, 99, 235, 0.9);
    color: #ffffff;
  }

  .micro-btn.copied {
    background: rgba(22, 163, 74, 0.9);
    color: #ffffff;
  }

  .micro-btn.danger:hover {
    background: rgba(220, 38, 38, 0.9);
    color: #ffffff;
  }
</style>
