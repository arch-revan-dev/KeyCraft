<script lang="ts">
  import {
    Pin,
    Pencil,
    Copy,
    Trash2,
    X,
    Eye,
    EyeOff,
    FolderInput,
    ArrowUpRight,
    Check,
  } from 'lucide-svelte';
  import { getPinThumbnailUrl } from '../lib/ipc';
  import type { PinSummary } from '../lib/types';

  interface Props {
    pins: PinSummary[];
    open: boolean;
    folderMotion: 'idle' | 'catching' | 'bouncing' | 'pulling';
    faded?: boolean;
    editingPinId?: number | null;
    ontoggle: () => void;
    onpullout: (pin: PinSummary, sourceRect: DOMRect | null) => void;
    ontuckin: (pin: PinSummary, sourceRect: DOMRect | null) => void;
    onedit: (pin: PinSummary) => void;
    oncopy: (pin: PinSummary) => void;
    ondelete: (pin: PinSummary) => void;
    onshowall: () => void;
    ontuckall: () => void;
  }

  let {
    pins,
    open,
    folderMotion,
    faded = false,
    editingPinId = null,
    ontoggle,
    onpullout,
    ontuckin,
    onedit,
    oncopy,
    ondelete,
    onshowall,
    ontuckall,
  }: Props = $props();

  let copiedId = $state<number | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | null = null;

  const activeOnScreenCount = $derived(pins.filter((p) => p.pinned_on_screen).length);
  const peekPins = $derived(pins.slice(0, 3));
  const flapOpen = $derived(open || folderMotion === 'catching' || folderMotion === 'pulling');

  function handleCopyClick(pin: PinSummary) {
    oncopy(pin);
    copiedId = pin.id;
    if (copyTimer !== null) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copiedId = null;
    }, 1200);
  }
</script>

<div
  class="pin-dock"
  class:faded={faded && !open}
  role="region"
  aria-label="Папочка закреплённых скриншотов"
  onpointerdown={(e) => {
    e.stopPropagation();
  }}
  onwheel={(e) => e.stopPropagation()}
>
  {#if open}
    <div class="pin-drawer" role="dialog" tabindex="-1" aria-label="Закреплённые скриншоты">
      <div class="drawer-header">
        <div class="drawer-title-group">
          <Pin size={14} strokeWidth={1.7} />
          <span class="drawer-title">Папочка закрепов</span>
          <span class="drawer-count mono tabular">
            {#if activeOnScreenCount > 0}
              {activeOnScreenCount} на экране · {pins.length}
            {:else}
              {pins.length}
            {/if}
          </span>
        </div>
        <div class="drawer-header-actions">
          {#if pins.length > 0}
            <button
              type="button"
              class="hdr-btn"
              title="Вытащить все закрепы на экран"
              onclick={onshowall}
            >
              <Eye size={13} strokeWidth={1.6} />
            </button>
            <button
              type="button"
              class="hdr-btn"
              title="Свернуть все закрепы в папочку"
              onclick={ontuckall}
            >
              <EyeOff size={13} strokeWidth={1.6} />
            </button>
          {/if}
          <button type="button" class="hdr-btn" title="Свернуть папочку" onclick={ontoggle}>
            <X size={14} strokeWidth={1.7} />
          </button>
        </div>
      </div>

      {#if pins.length === 0}
        <div class="drawer-empty">
          <div class="empty-title">Папочка пока пуста</div>
          <div class="empty-sub">
            Выделите область и нажмите «Закрепить» или «В папочку» — скриншоты сохранятся здесь, их можно вытаскивать на экран, масштабировать и редактировать отдельно.
          </div>
        </div>
      {:else}
        <div class="drawer-list">
          {#each pins as pin, idx (pin.id)}
            <div
              class="pin-card"
              class:on-screen={pin.pinned_on_screen}
              class:editing={editingPinId === pin.id}
              style={`--stagger:${Math.min(idx, 6) * 28}ms`}
            >
              <button
                type="button"
                class="thumb-wrap"
                title="Открыть в редакторе закрепа"
                onclick={() => onedit(pin)}
              >
                <img
                  src={getPinThumbnailUrl(pin)}
                  alt={`Закреп #${pin.id}`}
                  class="thumb-img"
                  draggable="false"
                />
                <span class="thumb-edit-badge">
                  <Pencil size={11} strokeWidth={1.8} />
                </span>
              </button>

              <div class="card-body">
                <div class="card-meta">
                  <span class="card-id">Закреп #{pin.id}</span>
                  <span class="card-dim mono tabular">{pin.width} × {pin.height}</span>
                </div>
                <div class="card-status-row">
                  <span class="status-pill" class:live={pin.pinned_on_screen}>
                    <span class="status-dot"></span>
                    {pin.pinned_on_screen ? 'На экране' : 'В папочке'}
                  </span>
                  {#if pin.scale !== 1}
                    <span class="scale-pill mono tabular">{Math.round(pin.scale * 100)}%</span>
                  {/if}
                </div>

                <div class="card-actions">
                  {#if pin.pinned_on_screen}
                    <button
                      type="button"
                      class="card-btn tuck"
                      title="Убрать с экрана в папочку"
                      onclick={(e) => {
                        const card = (e.currentTarget as HTMLElement).closest('.pin-card');
                        ontuckin(pin, card ? card.getBoundingClientRect() : null);
                      }}
                    >
                      <FolderInput size={12} strokeWidth={1.7} />
                      <span>В папку</span>
                    </button>
                  {:else}
                    <button
                      type="button"
                      class="card-btn pull"
                      title="Вытащить поверх всех окон"
                      onclick={(e) => {
                        const card = (e.currentTarget as HTMLElement).closest('.pin-card');
                        onpullout(pin, card ? card.getBoundingClientRect() : null);
                      }}
                    >
                      <ArrowUpRight size={12} strokeWidth={1.8} />
                      <span>Вытащить</span>
                    </button>
                  {/if}

                  <button
                    type="button"
                    class="card-icon-btn"
                    title="Редактировать закреп отдельно"
                    onclick={() => onedit(pin)}
                  >
                    <Pencil size={12} strokeWidth={1.7} />
                  </button>

                  <button
                    type="button"
                    class="card-icon-btn"
                    class:copied={copiedId === pin.id}
                    title="Копировать в буфер"
                    onclick={() => handleCopyClick(pin)}
                  >
                    {#if copiedId === pin.id}
                      <Check size={12} strokeWidth={2} />
                    {:else}
                      <Copy size={12} strokeWidth={1.7} />
                    {/if}
                  </button>

                  <button
                    type="button"
                    class="card-icon-btn danger"
                    title="Удалить закреп навсегда"
                    onclick={() => ondelete(pin)}
                  >
                    <Trash2 size={12} strokeWidth={1.7} />
                  </button>
                </div>
              </div>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  {/if}

  <button
    type="button"
    class="folder-trigger"
    class:open={flapOpen}
    class:bouncing={folderMotion === 'bouncing'}
    class:catching={folderMotion === 'catching'}
    class:pulling={folderMotion === 'pulling'}
    title={open ? 'Свернуть папочку закрепов' : `Папочка закрепов (${pins.length}) — нажмите, чтобы открыть`}
    onclick={ontoggle}
  >
    <div class="folder-visual">
      <div class="folder-tab"></div>
      <div class="folder-back"></div>

      <div class="folder-sheets">
        {#if peekPins.length === 0}
          <div class="empty-sheet"></div>
        {:else}
          {#each peekPins as p, i (p.id)}
            <div class="peek-card" style={`--peek-idx:${i}`}>
              <img src={getPinThumbnailUrl(p)} alt="" draggable="false" />
            </div>
          {/each}
        {/if}
      </div>

      <div class="folder-flap">
        <span class="flap-sheen"></span>
        <span class="flap-pin-mark">
          <Pin size={12} strokeWidth={1.8} />
        </span>
      </div>
    </div>

    <div class="folder-meta">
      <span class="folder-label">Закрепы</span>
      <span class="folder-sub">
        {#if pins.length === 0}
          Пусто
        {:else if activeOnScreenCount > 0}
          {activeOnScreenCount} на экране
        {:else}
          В папке: {pins.length}
        {/if}
      </span>
    </div>

    {#if pins.length > 0}
      <span class="folder-badge mono tabular" class:live={activeOnScreenCount > 0}>
        {pins.length}
      </span>
    {/if}
  </button>
</div>

<style>
  .pin-dock {
    position: fixed;
    left: 16px;
    bottom: 16px;
    z-index: 26;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    transition: opacity 120ms ease;
  }

  .pin-dock.faded {
    opacity: 0.22;
    pointer-events: none;
  }

  /* Animated 3D-Flap Studio Folder Trigger */
  .folder-trigger {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 10px;
    padding: 8px 14px 8px 10px;
    border-radius: 14px;
    background: rgba(20, 21, 27, 0.92);
    backdrop-filter: blur(14px);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow:
      0 10px 28px rgba(0, 0, 0, 0.45),
      inset 0 1px 0 rgba(255, 255, 255, 0.08);
    cursor: pointer;
    color: #f4f4f5;
    transition:
      transform 180ms cubic-bezier(0.22, 1, 0.36, 1),
      border-color 150ms ease,
      background-color 150ms ease,
      box-shadow 180ms ease;
  }

  .folder-trigger:hover {
    border-color: rgba(96, 165, 250, 0.45);
    background: rgba(24, 26, 34, 0.96);
    transform: translateY(-2px);
    box-shadow:
      0 14px 32px rgba(0, 0, 0, 0.5),
      0 0 0 1px rgba(79, 139, 255, 0.16);
  }

  .folder-trigger.catching {
    border-color: rgba(96, 165, 250, 0.75);
    box-shadow:
      0 12px 32px rgba(37, 99, 235, 0.35),
      0 0 0 2px rgba(96, 165, 250, 0.35);
    transform: scale(1.06) translateY(-2px);
  }

  .folder-trigger.bouncing {
    animation: folderCatchBounce 420ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  @keyframes folderCatchBounce {
    0% {
      transform: scale(1.06) translateY(-2px);
    }
    38% {
      transform: scale(0.94) translateY(2px);
    }
    72% {
      transform: scale(1.04) translateY(-1px);
    }
    100% {
      transform: scale(1) translateY(0);
    }
  }

  .folder-visual {
    position: relative;
    width: 46px;
    height: 36px;
    perspective: 260px;
    flex-shrink: 0;
  }

  .folder-tab {
    position: absolute;
    top: 1px;
    left: 2px;
    width: 19px;
    height: 8px;
    border-radius: 4px 4px 0 0;
    background: linear-gradient(180deg, #3b82f6 0%, #2563eb 100%);
    opacity: 0.9;
  }

  .folder-back {
    position: absolute;
    inset: 6px 0 0 0;
    border-radius: 5px 7px 7px 7px;
    background: linear-gradient(180deg, #1e3a6e 0%, #172542 100%);
    border: 1px solid rgba(96, 165, 250, 0.35);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.14);
  }

  .folder-sheets {
    position: absolute;
    left: 4px;
    right: 4px;
    top: 5px;
    bottom: 5px;
    pointer-events: none;
  }

  .empty-sheet {
    position: absolute;
    inset: 4px 3px 3px 3px;
    border-radius: 3px;
    background: rgba(255, 255, 255, 0.12);
    border: 1px dashed rgba(255, 255, 255, 0.2);
    transition: transform 220ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .folder-trigger:hover .empty-sheet,
  .folder-trigger.open .empty-sheet {
    transform: translateY(-4px);
  }

  .peek-card {
    position: absolute;
    left: 2px;
    right: 2px;
    top: 2px;
    height: 22px;
    border-radius: 3px;
    overflow: hidden;
    background: #0f172a;
    border: 1px solid rgba(255, 255, 255, 0.36);
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.45);
    transform-origin: bottom center;
    transform: translateY(calc(var(--peek-idx) * 2px - 2px))
      rotate(calc((var(--peek-idx) - 1) * 5deg));
    transition: transform 240ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .peek-card img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .folder-trigger:hover .peek-card,
  .folder-trigger.open .peek-card {
    transform: translateY(calc(-9px - var(--peek-idx) * 2px))
      rotate(calc((var(--peek-idx) - 1) * 9deg))
      scale(1.04);
  }

  .folder-trigger.pulling .peek-card {
    transform: translateY(-13px) rotate(calc((var(--peek-idx) - 1) * 11deg)) scale(1.06);
  }

  .folder-flap {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 24px;
    border-radius: 6px 6px 7px 7px;
    background: linear-gradient(165deg, rgba(59, 130, 246, 0.92) 0%, rgba(29, 78, 216, 0.94) 100%);
    border: 1px solid rgba(147, 197, 253, 0.45);
    box-shadow:
      0 -1px 4px rgba(0, 0, 0, 0.28),
      inset 0 1px 0 rgba(255, 255, 255, 0.32);
    transform-origin: bottom center;
    transform: rotateX(0deg);
    transition: transform 260ms cubic-bezier(0.22, 1, 0.36, 1);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }

  .folder-trigger:hover .folder-flap,
  .folder-trigger.open .folder-flap {
    transform: rotateX(-34deg);
  }

  .folder-trigger.catching .folder-flap {
    transform: rotateX(-44deg);
  }

  .flap-sheen {
    position: absolute;
    inset: 0;
    background: linear-gradient(125deg, rgba(255, 255, 255, 0.24) 0%, transparent 55%);
    pointer-events: none;
  }

  .flap-pin-mark {
    display: inline-flex;
    color: rgba(255, 255, 255, 0.92);
    filter: drop-shadow(0 1px 1px rgba(0, 0, 0, 0.3));
  }

  .folder-meta {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    line-height: 1.2;
  }

  .folder-label {
    font-size: 12.5px;
    font-weight: 600;
    color: #f4f4f5;
  }

  .folder-sub {
    font-size: 10.5px;
    color: #a1a1aa;
  }

  .folder-badge {
    position: absolute;
    top: -6px;
    right: -6px;
    min-width: 20px;
    height: 20px;
    padding: 0 5px;
    border-radius: 999px;
    background: #27272a;
    border: 1.5px solid rgba(255, 255, 255, 0.2);
    color: #f4f4f5;
    font-size: 11px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    box-shadow: 0 3px 10px rgba(0, 0, 0, 0.45);
  }

  .folder-badge.live {
    background: #2563eb;
    border-color: #93c5fd;
    color: #ffffff;
  }

  /* Expandable Pin Drawer */
  .pin-drawer {
    width: 356px;
    max-width: calc(100vw - 32px);
    max-height: min(56vh, 460px);
    display: flex;
    flex-direction: column;
    border-radius: 14px;
    background: rgba(19, 20, 26, 0.95);
    backdrop-filter: blur(18px);
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow:
      0 18px 46px rgba(0, 0, 0, 0.56),
      inset 0 1px 0 rgba(255, 255, 255, 0.08);
    overflow: hidden;
    transform-origin: bottom left;
    animation: drawerPopIn 220ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  @keyframes drawerPopIn {
    from {
      opacity: 0;
      transform: translateY(14px) scale(0.94);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .drawer-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 10px 10px 12px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.09);
    background: rgba(255, 255, 255, 0.02);
  }

  .drawer-title-group {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    color: #60a5fa;
  }

  .drawer-title {
    font-size: 12.5px;
    font-weight: 600;
    color: #f4f4f5;
  }

  .drawer-count {
    font-size: 10.5px;
    color: #a1a1aa;
    background: rgba(255, 255, 255, 0.06);
    padding: 1px 6px;
    border-radius: 999px;
  }

  .drawer-header-actions {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }

  .hdr-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: #a1a1aa;
    cursor: pointer;
    transition: background-color 110ms ease, color 110ms ease;
  }

  .hdr-btn:hover {
    background: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  .drawer-empty {
    padding: 20px 16px;
    text-align: center;
  }

  .empty-title {
    font-size: 12.5px;
    font-weight: 600;
    color: #e4e4e7;
    margin-bottom: 5px;
  }

  .empty-sub {
    font-size: 11px;
    line-height: 1.45;
    color: #9ca3af;
  }

  .drawer-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px;
    overflow-y: auto;
  }

  .pin-card {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px;
    border-radius: 10px;
    background: rgba(255, 255, 255, 0.04);
    border: 1px solid rgba(255, 255, 255, 0.08);
    transition:
      background-color 120ms ease,
      border-color 120ms ease,
      transform 160ms ease;
    animation: cardSlideOut 240ms cubic-bezier(0.22, 1, 0.36, 1) backwards;
    animation-delay: var(--stagger, 0ms);
  }

  @keyframes cardSlideOut {
    from {
      opacity: 0;
      transform: translateY(10px) scale(0.97);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .pin-card:hover {
    background: rgba(255, 255, 255, 0.075);
    border-color: rgba(255, 255, 255, 0.16);
  }

  .pin-card.on-screen {
    border-color: rgba(59, 130, 246, 0.36);
    background: rgba(37, 99, 235, 0.08);
  }

  .pin-card.editing {
    border-color: #60a5fa;
    box-shadow: 0 0 0 1px rgba(96, 165, 250, 0.35);
  }

  .thumb-wrap {
    position: relative;
    width: 82px;
    height: 58px;
    flex-shrink: 0;
    padding: 0;
    border-radius: 7px;
    overflow: hidden;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: #121216;
    cursor: pointer;
  }

  .thumb-img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    transition: transform 180ms ease;
  }

  .thumb-wrap:hover .thumb-img {
    transform: scale(1.06);
  }

  .thumb-edit-badge {
    position: absolute;
    right: 4px;
    bottom: 4px;
    width: 18px;
    height: 18px;
    border-radius: 5px;
    background: rgba(18, 18, 24, 0.85);
    color: #e4e4e7;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    opacity: 0;
    transition: opacity 120ms ease;
  }

  .thumb-wrap:hover .thumb-edit-badge {
    opacity: 1;
  }

  .card-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .card-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .card-id {
    font-size: 12px;
    font-weight: 600;
    color: #f4f4f5;
  }

  .card-dim {
    font-size: 10.5px;
    color: #9ca3af;
  }

  .card-status-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .status-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 10.5px;
    color: #a1a1aa;
  }

  .status-pill.live {
    color: #60a5fa;
    font-weight: 500;
  }

  .status-dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    background: #52525b;
  }

  .status-pill.live .status-dot {
    background: #3b82f6;
    box-shadow: 0 0 6px rgba(59, 130, 246, 0.75);
  }

  .scale-pill {
    font-size: 10px;
    color: #a1a1aa;
    background: rgba(255, 255, 255, 0.06);
    padding: 0 5px;
    border-radius: 4px;
  }

  .card-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-top: 2px;
  }

  .card-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 8px;
    border-radius: 6px;
    border: 1px solid transparent;
    font-size: 11px;
    font-weight: 600;
    cursor: pointer;
    transition: background-color 110ms ease, color 110ms ease, border-color 110ms ease;
  }

  .card-btn.pull {
    background: #2563eb;
    color: #ffffff;
  }

  .card-btn.pull:hover {
    background: #1d4ed8;
  }

  .card-btn.tuck {
    background: rgba(255, 255, 255, 0.08);
    border-color: rgba(255, 255, 255, 0.12);
    color: #e4e4e7;
  }

  .card-btn.tuck:hover {
    background: rgba(255, 255, 255, 0.14);
    color: #ffffff;
  }

  .card-icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: rgba(255, 255, 255, 0.06);
    color: #d4d4d8;
    cursor: pointer;
    transition: background-color 110ms ease, color 110ms ease;
  }

  .card-icon-btn:hover {
    background: rgba(255, 255, 255, 0.14);
    color: #ffffff;
  }

  .card-icon-btn.copied {
    background: rgba(34, 197, 94, 0.22);
    color: #4ade80;
  }

  .card-icon-btn.danger:hover {
    background: rgba(239, 68, 68, 0.22);
    color: #f87171;
  }
</style>
