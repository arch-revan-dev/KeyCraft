<script lang="ts">
  import { Camera, AppWindow, Maximize, Timer, ExternalLink } from 'lucide-svelte';
  import SettingGroup from '../components/SettingGroup.svelte';
  import SettingRow from '../components/SettingRow.svelte';
  import Toggle from '../components/Toggle.svelte';
  import SegmentedControl from '../components/SegmentedControl.svelte';
  import KeyRecorder from '../components/KeyRecorder.svelte';
  import {
    cloneConfig,
    createDefaultConfig,
    openWindowsKeyboardSettings,
    setOsSnippingPrtScEnabled,
    triggerScreenshot,
  } from '../lib/ipc';
  import type { KeyCraftConfig, RuntimeStatus, ScreenshotFormat } from '../lib/types';

  interface Props {
    config: KeyCraftConfig;
    status: RuntimeStatus | null;
    onupdate: (next: KeyCraftConfig) => void;
    onrefreshStatus?: () => void;
  }

  let { config, status, onupdate, onrefreshStatus }: Props = $props();

  const PALETTE = ['#DC2626', '#EA580C', '#EAB308', '#16A34A', '#2563EB', '#9333EA', '#18181B', '#FFFFFF'];
  const DEFAULT_HOTKEYS = createDefaultConfig().hotkeys;

  let osSnippingEnabled = $state(false);
  let osToggleHint = $state('');
  let delayCountdown = $state<number | null>(null);
  let delayTimer: ReturnType<typeof setInterval> | null = null;

  $effect(() => {
    if (status) {
      osSnippingEnabled = status.os_snipping_prtsc_enabled;
    }
  });

  $effect(() => {
    return () => {
      if (delayTimer !== null) {
        clearInterval(delayTimer);
        delayTimer = null;
      }
    };
  });

  async function triggerDelayedRegion() {
    if (!config.screenshot.enabled || delayCountdown !== null) return;
    delayCountdown = 3;
    if (delayTimer !== null) clearInterval(delayTimer);
    delayTimer = setInterval(() => {
      if (delayCountdown !== null && delayCountdown > 1) {
        delayCountdown -= 1;
      } else {
        delayCountdown = null;
        if (delayTimer !== null) {
          clearInterval(delayTimer);
          delayTimer = null;
        }
      }
    }, 1000);
    try {
      await triggerScreenshot('region', 3000);
    } catch {
      delayCountdown = null;
      if (delayTimer !== null) {
        clearInterval(delayTimer);
        delayTimer = null;
      }
    }
  }

  function patch(mutator: (draft: KeyCraftConfig) => void) {
    const next = cloneConfig(config);
    mutator(next);
    onupdate(next);
  }

  async function toggleWindowsPrtScOverride(takeOverFromWindows: boolean) {
    try {
      const stillSnipping = await setOsSnippingPrtScEnabled(!takeOverFromWindows);
      osSnippingEnabled = stillSnipping;
      osToggleHint = !stillSnipping
        ? 'Перехват PrintScreen в Ножницах Windows отключён (PrintScreen передан KeyCraft)'
        : 'Восстановлен стандартный перехват PrintScreen Ножницами Windows';
      onrefreshStatus?.();
    } catch (err) {
      osToggleHint = err instanceof Error ? err.message : 'Не удалось изменить настройку Windows';
    }
  }
</script>

<div class="view-stack">
  <SettingGroup title="Скриншотер">
    <SettingRow
      title="Включить встроенный скриншотер"
      description="Отключите, если хотите пользоваться стандартными Ножницами Windows"
    >
      <Toggle
        checked={config.screenshot.enabled}
        ariaLabel="Включить встроенный скриншотер"
        onchange={(v) => patch((c) => (c.screenshot.enabled = v))}
      />
    </SettingRow>

    <SettingRow
      title="Передать клавишу PrintScreen в KeyCraft"
      description="Отключает системный запуск Ножниц Windows по PrintScreen — скриншотер открывается мгновенно"
    >
      <div class="win-prtsc-controls">
        <button
          type="button"
          class="btn btn-ghost"
          title="Открыть настройки клавиатуры в Параметрах Windows"
          onclick={() => openWindowsKeyboardSettings()}
        >
          <ExternalLink size={13} strokeWidth={1.5} />
          Параметры Windows
        </button>
        <Toggle
          checked={!osSnippingEnabled}
          ariaLabel="Передать клавишу PrintScreen в KeyCraft"
          onchange={toggleWindowsPrtScOverride}
        />
      </div>
    </SettingRow>
  </SettingGroup>

  {#if config.screenshot.enabled && osSnippingEnabled}
    <div class="inline-warn">
      В Windows сейчас включён запуск Ножниц по PrintScreen, из-за чего скриншотер открывается с задержкой. Включите переключатель выше для мгновенного отклика.
    </div>
  {:else if osToggleHint}
    <div class="inline-ok">{osToggleHint}</div>
  {/if}

  <div class="shot-body" class:disabled={!config.screenshot.enabled}>
  <div class="quick-capture">
    <button type="button" class="btn btn-primary" disabled={!config.screenshot.enabled} onclick={() => triggerScreenshot('region')}>
      <Camera size={14} strokeWidth={1.5} />
      Снять область
    </button>
    <button type="button" class="btn" disabled={!config.screenshot.enabled} onclick={() => triggerScreenshot('window')}>
      <AppWindow size={14} strokeWidth={1.5} />
      Активное окно
    </button>
    <button type="button" class="btn" disabled={!config.screenshot.enabled} onclick={() => triggerScreenshot('fullscreen')}>
      <Maximize size={14} strokeWidth={1.5} />
      Весь экран
    </button>
    <button
      type="button"
      class="btn"
      disabled={!config.screenshot.enabled || delayCountdown !== null}
      title="Снять область с задержкой 3 секунды — удобно для выпадающих меню и подсказок"
      onclick={triggerDelayedRegion}
    >
      <Timer size={14} strokeWidth={1.5} />
      {delayCountdown !== null ? `Через ${delayCountdown} с…` : 'Через 3 сек'}
    </button>
  </div>

  <SettingGroup title="Редактор и аннотации">
    <SettingRow
      title="Лупа под курсором"
      description="Показывает увеличенный участок и точный размер области выделения"
    >
      <Toggle
        checked={config.screenshot.show_magnifier}
        ariaLabel="Лупа под курсором"
        onchange={(v) => patch((c) => (c.screenshot.show_magnifier = v))}
      />
    </SettingRow>

    <SettingRow
      title="Копировать в буфер при сохранении"
      description="При сохранении файла через Ctrl+S снимок также копируется в буфер обмена"
    >
      <Toggle
        checked={config.screenshot.copy_after_save}
        ariaLabel="Копировать в буфер при сохранении"
        onchange={(v) => patch((c) => (c.screenshot.copy_after_save = v))}
      />
    </SettingRow>

    <SettingRow title="Цвет по умолчанию" description="Используется для кисти, стрелок, маркера и текста">
      <div class="swatches">
        {#each PALETTE as color}
          <button
            type="button"
            class="swatch"
            class:selected={config.screenshot.default_color === color}
            style={`background:${color}`}
            aria-label={`Цвет ${color}`}
            onclick={() => patch((c) => (c.screenshot.default_color = color))}
          ></button>
        {/each}
      </div>
    </SettingRow>

    <SettingRow title="Толщина линий по умолчанию" description="Применяется к кисти, стрелкам, рамкам, линиям и размеру текста">
      <SegmentedControl
        options={[
          { value: '2', label: 'Тонкая (2px)' },
          { value: '3', label: 'Средняя (3px)' },
          { value: '5', label: 'Толстая (5px)' },
          { value: '9', label: 'Жирная (9px)' },
        ]}
        value={String(config.screenshot.default_stroke_width)}
        onchange={(v) => patch((c) => (c.screenshot.default_stroke_width = Number(v)))}
      />
    </SettingRow>
  </SettingGroup>

  <SettingGroup title="Сохранение файлов">
    <SettingRow
      title="Формат сохранения"
      description="PNG — максимальная чёткость текста и интерфейса; JPEG — меньший размер файла"
    >
      <SegmentedControl
        options={[
          { value: 'png', label: 'PNG (без потерь)' },
          { value: 'jpeg', label: 'JPEG (95%)' },
        ]}
        value={config.screenshot.image_format ?? 'png'}
        onchange={(v) => patch((c) => (c.screenshot.image_format = v as ScreenshotFormat))}
      />
    </SettingRow>

    <SettingRow
      title="Папка для снимков"
      description={status ? `По умолчанию: ${status.default_screenshots_dir}` : 'Оставьте пустой для Изображения\\KeyCraft'}
    >
      <input
        type="text"
        class="dir-input mono"
        value={config.screenshot.save_dir}
        placeholder="По умолчанию"
        onchange={(e) =>
          patch((c) => (c.screenshot.save_dir = (e.target as HTMLInputElement).value))}
      />
    </SettingRow>

    <SettingRow title="Шаблон имени файла" description="Формат даты: %Y (год), %m (месяц), %d (день), %H, %M, %S">
      <input
        type="text"
        class="dir-input mono"
        value={config.screenshot.filename_pattern}
        onchange={(e) =>
          patch((c) => (c.screenshot.filename_pattern = (e.target as HTMLInputElement).value))}
      />
    </SettingRow>
  </SettingGroup>

  <SettingGroup title="Горячие клавиши скриншотера">
    <SettingRow title="Скриншот области" description="Выделение области экрана с редактором и закреплением">
      <KeyRecorder
        value={config.hotkeys.screenshot_region}
        defaultValue={DEFAULT_HOTKEYS.screenshot_region}
        onchange={(v) => patch((c) => (c.hotkeys.screenshot_region = v))}
      />
    </SettingRow>
    <SettingRow title="Скриншот активного окна" description="Автоматическое выделение границ текущего окна">
      <KeyRecorder
        value={config.hotkeys.screenshot_window}
        defaultValue={DEFAULT_HOTKEYS.screenshot_window}
        onchange={(v) => patch((c) => (c.hotkeys.screenshot_window = v))}
      />
    </SettingRow>
    <SettingRow title="Скриншот всего экрана" description="Полный снимок всех подключённых мониторов">
      <KeyRecorder
        value={config.hotkeys.screenshot_fullscreen}
        defaultValue={DEFAULT_HOTKEYS.screenshot_fullscreen}
        onchange={(v) => patch((c) => (c.hotkeys.screenshot_fullscreen = v))}
      />
    </SettingRow>
  </SettingGroup>
  </div>
</div>

<style>
  .view-stack {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .shot-body {
    display: flex;
    flex-direction: column;
    gap: 18px;
    transition: opacity var(--dur-fast) var(--ease);
  }

  .shot-body.disabled {
    opacity: 0.45;
    pointer-events: none;
  }

  .inline-warn {
    font-size: 12px;
    color: var(--text-primary);
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    border-left: 3px solid var(--accent);
    border-radius: var(--radius-md);
    padding: 9px 12px;
  }

  .inline-ok {
    font-size: 12px;
    color: var(--semantic-success);
    padding: 0 2px;
  }

  .quick-capture {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .win-prtsc-controls {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .swatches {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .swatch {
    width: 20px;
    height: 20px;
    border-radius: 999px;
    border: 1px solid var(--border-strong);
    cursor: pointer;
    padding: 0;
    transition: transform var(--dur-fast) var(--ease);
  }

  .swatch:hover {
    transform: scale(1.08);
  }

  .swatch.selected {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .dir-input {
    width: 230px;
    height: 28px;
    font-size: 12px;
  }
</style>
