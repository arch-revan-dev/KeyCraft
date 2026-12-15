import { invoke } from '@tauri-apps/api/core';
import type {
  CaptureMetadata,
  EngineAction,
  KeyCraftConfig,
  PinSummary,
  RunningAppInfo,
  RuntimeStatus,
  SandboxInputDto,
  UpdateInfo,
} from './types';

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export function createDefaultConfig(): KeyCraftConfig {
  return {
    version: 1,
    enabled: true,
    layout: {
      auto_switch: true,
      fix_capslock: true,
      single_symbol_swap: true,
      undo_on_backspace: false,
      auto_learn_enabled: true,
      auto_learn_threshold: 3,
      switch_system_layout: true,
    },
    typos: {
      enabled: true,
      min_word_length: 3,
    },
    lists_case: {
      auto_capitalize_sentences: true,
      always_capitalize_first: false,
      remove_space_before_punctuation: true,
      double_space_period: true,
      smart_lists: true,
    },
    snippets: [
      { id: 'rub', triggers: ['р-', 'Р-'], replacement: '₽', activation: 'space', any_layout: true, enabled: true },
      { id: 'mdash', triggers: ['---'], replacement: '—', activation: 'space', any_layout: true, enabled: true },
      { id: 'laquo', triggers: ['<<'], replacement: '«', activation: 'instant', any_layout: true, enabled: true },
      { id: 'raquo', triggers: ['>>'], replacement: '»', activation: 'instant', any_layout: true, enabled: true },
      { id: 'plusminus', triggers: ['+-'], replacement: '±', activation: 'space', any_layout: true, enabled: true },
      { id: 'arrow', triggers: ['->'], replacement: '→', activation: 'space', any_layout: true, enabled: true },
      { id: 'copyright', triggers: ['(c)', '(C)'], replacement: '©', activation: 'instant', any_layout: true, enabled: true },
    ],
    dictionary: [],
    app_rules: [
      { process_name: 'WindowsTerminal.exe', display_name: 'Windows Terminal', disable_auto_switch: true, disable_typos: true, disable_snippets: true, disable_lists: true, disable_all: true, pinned_layout: 'en' },
      { process_name: 'Code.exe', display_name: 'Visual Studio Code', disable_auto_switch: true, disable_typos: true, disable_snippets: false, disable_lists: true, disable_all: false, pinned_layout: 'en' },
      { process_name: 'idea64.exe', display_name: 'IntelliJ IDEA', disable_auto_switch: true, disable_typos: true, disable_snippets: false, disable_lists: true, disable_all: false, pinned_layout: 'en' },
      { process_name: 'pwsh.exe', display_name: 'PowerShell', disable_auto_switch: true, disable_typos: true, disable_snippets: true, disable_lists: true, disable_all: true, pinned_layout: 'en' },
      { process_name: 'cmd.exe', display_name: 'Командная строка', disable_auto_switch: true, disable_typos: true, disable_snippets: true, disable_lists: true, disable_all: true, pinned_layout: 'en' },
      { process_name: 'Alacritty.exe', display_name: 'Alacritty', disable_auto_switch: true, disable_typos: true, disable_snippets: true, disable_lists: true, disable_all: true, pinned_layout: 'en' },
      { process_name: 'wezterm-gui.exe', display_name: 'WezTerm', disable_auto_switch: true, disable_typos: true, disable_snippets: true, disable_lists: true, disable_all: true, pinned_layout: 'en' },
      { process_name: 'iTerm2', display_name: 'iTerm2', disable_auto_switch: true, disable_typos: true, disable_snippets: true, disable_lists: true, disable_all: true, pinned_layout: 'en' },
    ],
    hotkeys: {
      convert_selection_or_word: 'Pause',
      undo_last_action: 'Escape',
      swap_last_symbol: 'RAlt',
      cycle_case: 'Alt+Shift+U',
      add_to_dictionary: 'Ctrl+Alt+D',
      screenshot_region: 'PrintScreen',
      screenshot_window: 'Alt+PrintScreen',
      screenshot_fullscreen: 'Ctrl+PrintScreen',
    },
    screenshot: {
      enabled: true,
      save_dir: '',
      filename_pattern: 'KeyCraft_%Y-%m-%d_%H-%M-%S',
      show_magnifier: true,
      copy_after_save: true,
      default_color: '#DC2626',
      default_stroke_width: 3,
      image_format: 'png',
    },
    system: {
      theme: 'system',
      autostart: false,
      show_caret_badge: true,
      caret_badge_duration_ms: 700,
      auto_update: true,
    },
  };
}

export function cloneConfig(cfg: KeyCraftConfig): KeyCraftConfig {
  return JSON.parse(JSON.stringify(cfg)) as KeyCraftConfig;
}

// Browser-only dev preview state (used strictly when inspecting UI in Vite dev server outside Tauri)
let browserPreviewConfig: KeyCraftConfig = createDefaultConfig();

export async function getConfig(): Promise<KeyCraftConfig> {
  if (!isTauriRuntime()) return cloneConfig(browserPreviewConfig);
  return invoke<KeyCraftConfig>('get_config');
}

export async function saveConfig(config: KeyCraftConfig): Promise<KeyCraftConfig> {
  const plain = cloneConfig(config);
  if (!isTauriRuntime()) {
    browserPreviewConfig = plain;
    return cloneConfig(browserPreviewConfig);
  }
  return invoke<KeyCraftConfig>('save_config', { config: plain });
}

export async function resetConfig(): Promise<KeyCraftConfig> {
  if (!isTauriRuntime()) {
    browserPreviewConfig = createDefaultConfig();
    return cloneConfig(browserPreviewConfig);
  }
  return invoke<KeyCraftConfig>('reset_config');
}

export async function exportConfigJson(): Promise<string> {
  if (!isTauriRuntime()) return JSON.stringify(browserPreviewConfig, null, 2);
  return invoke<string>('export_config_json');
}

export async function importConfigJson(json: string): Promise<KeyCraftConfig> {
  if (!isTauriRuntime()) {
    const parsed = JSON.parse(json) as KeyCraftConfig;
    browserPreviewConfig = parsed;
    return cloneConfig(parsed);
  }
  return invoke<KeyCraftConfig>('import_config_json', { json });
}

export async function getRuntimeStatus(): Promise<RuntimeStatus> {
  if (!isTauriRuntime()) {
    return {
      enabled: browserPreviewConfig.enabled,
      layout: 'ru',
      ru_dict_size: 50000,
      en_dict_size: 50000,
      autostart: browserPreviewConfig.system.autostart,
      os_snipping_prtsc_enabled: false,
      elevated_mismatch: false,
      version: '0.2.2',
      config_path: 'C:\\Users\\user\\AppData\\Roaming\\KeyCraft\\config\\config.json',
      default_screenshots_dir: 'C:\\Users\\user\\Pictures\\KeyCraft',
    };
  }
  return invoke<RuntimeStatus>('get_runtime_status');
}

export async function relaunchElevated(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('relaunch_elevated');
}

export async function getUpdateStatus(): Promise<UpdateInfo> {
  if (!isTauriRuntime()) {
    return {
      current_version: '0.2.2',
      latest_version: null,
      update_available: false,
      release_url: null,
      download_url: null,
      sha256_url: null,
      asset_name: null,
      asset_size: null,
      notes: null,
      status: 'idle',
      message: null,
    };
  }
  return invoke<UpdateInfo>('get_update_status');
}

export async function checkForUpdate(): Promise<UpdateInfo> {
  if (!isTauriRuntime()) {
    return {
      current_version: '0.2.2',
      latest_version: '0.2.2',
      update_available: false,
      release_url: 'https://github.com/arch-revan-dev/KeyCraft/releases',
      download_url: null,
      sha256_url: null,
      asset_name: null,
      asset_size: null,
      notes: null,
      status: 'up_to_date',
      message: 'Установлена последняя версия',
    };
  }
  return invoke<UpdateInfo>('check_for_update');
}

export async function installUpdate(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('install_update');
}

export async function setOsSnippingPrtScEnabled(enabled: boolean): Promise<boolean> {
  if (!isTauriRuntime()) return enabled;
  return invoke<boolean>('set_os_snipping_prtsc_enabled', { enabled });
}

export async function openWindowsKeyboardSettings(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('open_windows_keyboard_settings');
}

export async function listRunningApps(): Promise<RunningAppInfo[]> {
  if (!isTauriRuntime()) {
    return [
      { process_name: 'chrome.exe', window_title: 'Google Chrome' },
      { process_name: 'Telegram.exe', window_title: 'Telegram' },
      { process_name: 'notepad.exe', window_title: 'Блокнот' },
    ];
  }
  return invoke<RunningAppInfo[]>('list_running_apps');
}

export async function sandboxProcessEvent(event: SandboxInputDto): Promise<EngineAction> {
  if (!isTauriRuntime()) {
    return { type: 'no_op' };
  }
  return invoke<EngineAction>('sandbox_process_event', { event });
}

export async function sandboxReset(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('sandbox_reset');
}

export async function triggerScreenshot(
  mode: 'region' | 'window' | 'fullscreen',
  delayMs = 0
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('trigger_screenshot', {
    mode,
    delayMs: delayMs > 0 ? delayMs : undefined,
  });
}

export async function getCaptureMetadata(): Promise<CaptureMetadata> {
  if (!isTauriRuntime()) {
    return {
      capture_id: 1,
      origin_x: 0,
      origin_y: 0,
      width: window.innerWidth,
      height: window.innerHeight,
      mode: 'region',
      active_window_rect: { x: 120, y: 80, width: 640, height: 420 },
      visible_windows: [{ x: 120, y: 80, width: 640, height: 420 }],
      show_magnifier: true,
      default_color: '#DC2626',
      default_stroke_width: 3,
      image_format: 'png',
      edit_pin_id: null,
    };
  }
  return invoke<CaptureMetadata>('get_capture_metadata');
}

export async function screenshotOverlayReady(): Promise<CaptureMetadata | null> {
  if (!isTauriRuntime()) return null;
  return invoke<CaptureMetadata | null>('screenshot_overlay_ready');
}

export async function screenshotReveal(captureId: number): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('screenshot_reveal', { captureId });
}

export async function getCaptureImageDataUrl(): Promise<string> {
  if (!isTauriRuntime()) return '';
  return invoke<string>('get_capture_image_data_url');
}

export async function screenshotCopyPng(pngBase64: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('screenshot_copy_png', { pngBase64 });
}

export async function screenshotSavePng(
  pngBase64: string,
  fileBase64?: string | null
): Promise<string> {
  if (!isTauriRuntime()) return 'KeyCraft_preview.png';
  return invoke<string>('screenshot_save_png', { pngBase64, fileBase64: fileBase64 ?? null });
}

let devPinSeq = 1;
let devPins: PinSummary[] = [];

export function getPinThumbnailUrl(pin: PinSummary): string {
  if (pin.preview_data_url) return pin.preview_data_url;
  return `http://keycraft-capture.localhost/pin/${pin.id}?v=${pin.revision}`;
}

export async function listPinnedScreenshots(): Promise<PinSummary[]> {
  if (!isTauriRuntime()) return [...devPins];
  return invoke<PinSummary[]>('list_pinned_screenshots');
}

export async function screenshotPinPng(
  pngBase64: string,
  screenX: number,
  screenY: number,
  stashOnly = false,
  closeOverlay?: boolean
): Promise<PinSummary> {
  if (!isTauriRuntime()) {
    const item: PinSummary = {
      id: devPinSeq++,
      width: 480,
      height: 280,
      screen_x: screenX,
      screen_y: screenY,
      scale: 1,
      pinned_on_screen: !stashOnly,
      revision: 1,
      created_at: Date.now(),
      preview_data_url: pngBase64,
    };
    devPins = [item, ...devPins];
    return item;
  }
  return invoke<PinSummary>('screenshot_pin_png', {
    pngBase64,
    screenX,
    screenY,
    stashOnly,
    closeOverlay: closeOverlay ?? !stashOnly,
  });
}

export async function pinSetVisible(id: number, visible: boolean): Promise<PinSummary> {
  if (!isTauriRuntime()) {
    devPins = devPins.map((p) => (p.id === id ? { ...p, pinned_on_screen: visible } : p));
    const found = devPins.find((p) => p.id === id);
    if (!found) throw new Error('pin not found');
    return found;
  }
  return invoke<PinSummary>('pin_set_visible', { id, visible });
}

export async function pinDropOnScreen(
  id: number,
  screenX: number,
  screenY: number,
  closeOverlay = false
): Promise<PinSummary> {
  if (!isTauriRuntime()) {
    devPins = devPins.map((p) =>
      p.id === id ? { ...p, screen_x: screenX, screen_y: screenY, pinned_on_screen: true } : p
    );
    const found = devPins.find((p) => p.id === id);
    if (!found) throw new Error('pin not found');
    return found;
  }
  return invoke<PinSummary>('pin_drop_on_screen', { id, screenX, screenY, closeOverlay });
}

export async function pinOpenEditor(id: number): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('pin_open_editor', { id });
}

export async function pinSaveEdited(id: number, pngBase64: string): Promise<PinSummary> {
  if (!isTauriRuntime()) {
    devPins = devPins.map((p) =>
      p.id === id ? { ...p, revision: p.revision + 1, preview_data_url: pngBase64 } : p
    );
    const found = devPins.find((p) => p.id === id);
    if (!found) throw new Error('pin not found');
    return found;
  }
  return invoke<PinSummary>('pin_save_edited', { id, pngBase64 });
}

export async function pinCopy(id: number): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('pin_copy', { id });
}

export async function pinDelete(id: number): Promise<void> {
  if (!isTauriRuntime()) {
    devPins = devPins.filter((p) => p.id !== id);
    return;
  }
  await invoke<void>('pin_delete', { id });
}

export async function pinsSetAllVisible(visible: boolean): Promise<PinSummary[]> {
  if (!isTauriRuntime()) {
    devPins = devPins.map((p) => ({ ...p, pinned_on_screen: visible }));
    return [...devPins];
  }
  return invoke<PinSummary[]>('pins_set_all_visible', { visible });
}

export async function screenshotClose(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>('screenshot_close');
}
