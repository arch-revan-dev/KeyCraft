<script lang="ts">
  import { onMount } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { Download, Upload, RotateCcw, Eraser, RefreshCw } from 'lucide-svelte';
  import SettingGroup from '../components/SettingGroup.svelte';
  import SettingRow from '../components/SettingRow.svelte';
  import Toggle from '../components/Toggle.svelte';
  import SegmentedControl from '../components/SegmentedControl.svelte';
  import {
    checkForUpdate,
    cloneConfig,
    exportConfigJson,
    getUpdateStatus,
    importConfigJson,
    installUpdate,
    isTauriRuntime,
    resetConfig,
    sandboxProcessEvent,
    sandboxReset,
  } from '../lib/ipc';
  import type {
    EngineAction,
    KeyCraftConfig,
    Language,
    RuntimeStatus,
    ThemeMode,
    UpdateInfo,
  } from '../lib/types';

  interface Props {
    config: KeyCraftConfig;
    status: RuntimeStatus | null;
    onupdate: (next: KeyCraftConfig) => void;
  }

  interface TraceItem {
    id: number;
    summary: string;
    latency: string;
  }

  let { config, status, onupdate }: Props = $props();

  let sandboxText = $state('');
  let sandboxLayout = $state<Language>('en');
  let trace = $state<TraceItem[]>([]);
  let importStatus = $state('');
  let updateInfo = $state<UpdateInfo | null>(null);
  let updateBusy = $state(false);
  let fileInput: HTMLInputElement | null = null;
  let traceSeq = 0;
  let eventQueue: Promise<void> = Promise.resolve();

  onMount(() => {
    let unlisten: (() => void) | null = null;
    (async () => {
      try {
        updateInfo = await getUpdateStatus();
      } catch {
        // ignore preview errors
      }
      if (isTauriRuntime()) {
        unlisten = await listen<UpdateInfo>('update-status', (evt) => {
          updateInfo = evt.payload;
          if (evt.payload.status !== 'downloading' && evt.payload.status !== 'installing') {
            updateBusy = false;
          }
        });
      }
    })();
    return () => {
      unlisten?.();
    };
  });

  function enqueueSandbox(task: () => Promise<void>) {
    eventQueue = eventQueue.then(task).catch(() => {});
  }

  function patch(mutator: (draft: KeyCraftConfig) => void) {
    const next = cloneConfig(config);
    mutator(next);
    onupdate(next);
  }

  function pushTrace(summary: string, elapsedUs: number) {
    traceSeq += 1;
    const latency = elapsedUs < 1000 ? `${elapsedUs} мкс` : `${(elapsedUs / 1000).toFixed(2)} мс`;
    trace = [{ id: traceSeq, summary, latency }, ...trace].slice(0, 6);
  }

  function applyActionToSandbox(action: EngineAction) {
    if (action.type === 'no_op') return;
    if (action.type === 'replace_text') {
      const chars = Array.from(sandboxText);
      const keep = Math.max(0, chars.length - action.backspace_count);
      sandboxText = chars.slice(0, keep).join('') + action.text;
      if (action.switch_layout) {
        sandboxLayout = action.switch_layout;
      }
      pushTrace(`${action.reason} → «${action.text.trimEnd()}»`, action.elapsed_us);
    } else if (action.type === 'insert_text') {
      sandboxText += action.text;
      pushTrace(`${action.reason}`, action.elapsed_us);
    }
  }

  // Deterministic preview helper when running Vite dev server outside Tauri
  function browserPreviewEvaluate(word: string): { text: string; reason: string; layout?: Language } | null {
    const map: Record<string, { text: string; reason: string; layout?: Language }> = {
      ghbdtn: { text: 'привет', reason: 'раскладка → RU', layout: 'ru' },
      Ghbdtn: { text: 'Привет', reason: 'раскладка → RU', layout: 'ru' },
      руддщ: { text: 'hello', reason: 'раскладка → EN', layout: 'en' },
      дуеэы: { text: "let's", reason: 'раскладка → EN', layout: 'en' },
      привте: { text: 'привет', reason: 'исправление опечатки' },
      '---': { text: '—', reason: 'сниппет (mdash)' },
      'р-': { text: '₽', reason: 'сниппет (rub)' },
      '->': { text: '→', reason: 'сниппет (arrow)' },
    };
    return map[word] ?? null;
  }

  function handleSandboxKeyDown(e: KeyboardEvent) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;

    if (!isTauriRuntime()) {
      if (e.key === ' ') {
        const parts = sandboxText.split(/\s+/);
        const last = parts[parts.length - 1] ?? '';
        const hit = browserPreviewEvaluate(last);
        if (hit) {
          e.preventDefault();
          sandboxText = sandboxText.slice(0, sandboxText.length - last.length) + hit.text + ' ';
          if (hit.layout) sandboxLayout = hit.layout;
          pushTrace(`${hit.reason} → «${hit.text}»`, 140);
        }
      }
      return;
    }

    if (e.key === 'Escape') {
      e.preventDefault();
      enqueueSandbox(async () => {
        const act = await sandboxProcessEvent({ kind: 'undo' });
        applyActionToSandbox(act);
      });
      return;
    }

    if (e.key === 'Backspace') {
      e.preventDefault();
      const chars = Array.from(sandboxText);
      chars.pop();
      sandboxText = chars.join('');
      enqueueSandbox(async () => {
        const act = await sandboxProcessEvent({ kind: 'backspace' });
        applyActionToSandbox(act);
      });
      return;
    }

    if (e.key === ' ') {
      e.preventDefault();
      const layout = sandboxLayout;
      sandboxText += ' ';
      enqueueSandbox(async () => {
        const act = await sandboxProcessEvent({ kind: 'space', layout });
        applyActionToSandbox(act);
      });
      return;
    }

    if (e.key === 'Tab') {
      e.preventDefault();
      const layout = sandboxLayout;
      sandboxText += '\t';
      enqueueSandbox(async () => {
        const act = await sandboxProcessEvent({ kind: 'tab', layout });
        applyActionToSandbox(act);
      });
      return;
    }

    if (e.key === 'Enter') {
      e.preventDefault();
      const layout = sandboxLayout;
      sandboxText += '\n';
      enqueueSandbox(async () => {
        const act = await sandboxProcessEvent({ kind: 'enter', layout });
        applyActionToSandbox(act);
      });
      return;
    }

    if (e.key.length === 1) {
      e.preventDefault();
      const ch = e.key;
      const detected: Language = /[а-яёА-ЯЁ]/.test(ch) ? 'ru' : /[a-zA-Z]/.test(ch) ? 'en' : sandboxLayout;
      sandboxLayout = detected;
      sandboxText += ch;
      enqueueSandbox(async () => {
        const act = await sandboxProcessEvent({ kind: 'char', ch, layout: detected });
        applyActionToSandbox(act);
      });
    }
  }

  async function clearSandbox() {
    sandboxText = '';
    trace = [];
    await sandboxReset();
  }

  async function handleExportAll() {
    const json = await exportConfigJson();
    const blob = new Blob([json], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'keycraft-config.json';
    a.click();
    URL.revokeObjectURL(url);
  }

  async function handleImportAll(e: Event) {
    const input = e.target as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    try {
      const json = await file.text();
      const loaded = await importConfigJson(json);
      onupdate(loaded);
      importStatus = 'Настройки успешно импортированы';
    } catch (err) {
      importStatus = err instanceof Error ? err.message : 'Не удалось загрузить файл настроек';
    } finally {
      input.value = '';
    }
  }

  async function handleResetDefaults() {
    const fresh = await resetConfig();
    onupdate(fresh);
    importStatus = 'Настройки сброшены к исходным значениям';
  }

  async function handleCheckUpdate() {
    updateBusy = true;
    try {
      updateInfo = await checkForUpdate();
    } catch (err) {
      updateInfo = {
        current_version: status?.version ?? '0.1.25',
        latest_version: null,
        update_available: false,
        release_url: null,
        download_url: null,
        sha256_url: null,
        asset_name: null,
        asset_size: null,
        notes: null,
        status: 'error',
        message: err instanceof Error ? err.message : String(err),
      };
    } finally {
      updateBusy = false;
    }
  }

  async function handleInstallUpdate() {
    updateBusy = true;
    try {
      await installUpdate();
    } catch (err) {
      updateInfo = {
        ...(updateInfo ?? {
          current_version: status?.version ?? '0.1.25',
          latest_version: null,
          update_available: false,
          release_url: null,
          download_url: null,
          sha256_url: null,
          asset_name: null,
          asset_size: null,
          notes: null,
        }),
        status: 'error',
        message: err instanceof Error ? err.message : String(err),
      };
      updateBusy = false;
    }
  }
</script>

<div class="view-stack">
  <SettingGroup title="Оформление и запуск">
    <SettingRow title="Тема интерфейса" description="Подстраивается под тему Windows или выбирается вручную">
      <SegmentedControl
        options={[
          { value: 'system' as ThemeMode, label: 'Система' },
          { value: 'light' as ThemeMode, label: 'Светлая' },
          { value: 'dark' as ThemeMode, label: 'Тёмная' },
        ]}
        value={config.system.theme}
        onchange={(v) => patch((c) => (c.system.theme = v))}
      />
    </SettingRow>

    <SettingRow
      title="Индикатор раскладки у курсора"
      description="Показывает небольшой значок RU / EN рядом с курсором при смене языка"
    >
      <Toggle
        checked={config.system.show_caret_badge}
        ariaLabel="Индикатор раскладки у курсора"
        onchange={(v) => patch((c) => (c.system.show_caret_badge = v))}
      />
    </SettingRow>

    <SettingRow title="Запускать вместе с Windows" description="Тихий запуск в трее без открытия окна настроек">
      <Toggle
        checked={config.system.autostart}
        ariaLabel="Запускать вместе с Windows"
        onchange={(v) => patch((c) => (c.system.autostart = v))}
      />
    </SettingRow>
  </SettingGroup>

  <SettingGroup title="Обновления">
    <SettingRow
      title="Автоматически проверять обновления"
      description="Проверяет выход новых версий и позволяет обновиться в один клик"
    >
      <Toggle
        checked={config.system.auto_update}
        ariaLabel="Автоматически проверять обновления"
        onchange={(v) => patch((c) => (c.system.auto_update = v))}
      />
    </SettingRow>

    <SettingRow
      title={`Текущая версия: v${status?.version ?? updateInfo?.current_version ?? '0.1.25'}`}
      description={updateInfo?.message ?? 'Нажмите «Проверить», чтобы узнать о выходе новой версии'}
    >
      <div class="row-btns">
        <button type="button" class="btn" disabled={updateBusy} onclick={handleCheckUpdate}>
          <RefreshCw size={13} strokeWidth={1.5} />
          {updateBusy ? 'Проверка…' : 'Проверить'}
        </button>
        {#if updateInfo?.update_available && updateInfo.latest_version}
          <button type="button" class="btn btn-primary" disabled={updateBusy} onclick={handleInstallUpdate}>
            <Download size={13} strokeWidth={1.5} />
            Обновить до v{updateInfo.latest_version}
          </button>
        {/if}
      </div>
    </SettingRow>
  </SettingGroup>

  <SettingGroup title="Резервная копия настроек">
    <SettingRow
      title="Перенос и сброс настроек"
      description="Сохраняет параметры, словарь, автоподмены и правила программ в один файл"
    >
      <div class="row-btns">
        <button type="button" class="btn" onclick={handleExportAll}>
          <Download size={13} strokeWidth={1.5} />
          Сохранить
        </button>
        <button type="button" class="btn" onclick={() => fileInput?.click()}>
          <Upload size={13} strokeWidth={1.5} />
          Загрузить
        </button>
        <button type="button" class="btn btn-danger" onclick={handleResetDefaults}>
          <RotateCcw size={13} strokeWidth={1.5} />
          Сброс
        </button>
        <input
          bind:this={fileInput}
          type="file"
          accept="application/json,.json"
          class="hidden-input"
          onchange={handleImportAll}
        />
      </div>
    </SettingRow>

    <div class="meta-strip">
      <span class="tabular">
        Встроенный словарь: {status?.ru_dict_size.toLocaleString('ru-RU') ?? '50 000'} RU ·
        {status?.en_dict_size.toLocaleString('ru-RU') ?? '50 000'} EN слов
      </span>
    </div>
  </SettingGroup>

  <SettingGroup title="Проверка набора">
    <div class="sandbox-wrap">
      <div class="sandbox-head">
        <span class="sandbox-hint">
          Попробуйте ввести <code class="mono">ghbdtn</code>, <code class="mono">дуеэы</code>,
          <code class="mono">привте</code> или <code class="mono">---</code> и нажмите пробел
        </span>
        <div class="sandbox-tools">
          <span class="badge mono">{sandboxLayout.toUpperCase()}</span>
          <button type="button" class="btn btn-ghost" onclick={clearSandbox}>
            <Eraser size={13} strokeWidth={1.5} />
            Очистить
          </button>
        </div>
      </div>

      <textarea
        bind:value={sandboxText}
        onkeydown={handleSandboxKeyDown}
        rows={3}
        class="sandbox-input"
        placeholder="Напечатайте здесь, чтобы проверить переключение раскладки, опечатки и автоподмены…"
      ></textarea>

      {#if trace.length > 0}
        <div class="trace-list">
          {#each trace as item (item.id)}
            <div class="trace-row">
              <span class="trace-summary">{item.summary}</span>
              <span class="trace-lat mono tabular">{item.latency}</span>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </SettingGroup>

  {#if importStatus}
    <div class="status-note">{importStatus}</div>
  {/if}
</div>

<style>
  .view-stack {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .sandbox-wrap {
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .sandbox-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .sandbox-hint {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .sandbox-tools {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .sandbox-input {
    width: 100%;
    resize: vertical;
    min-height: 76px;
    font-size: 13.5px;
    line-height: 1.5;
    background: var(--bg-content);
  }

  .trace-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding-top: 6px;
    border-top: 1px solid var(--border-subtle);
  }

  .trace-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11.5px;
    color: var(--text-secondary);
  }

  .trace-lat {
    color: var(--semantic-success);
  }

  .row-btns {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .hidden-input {
    display: none;
  }

  .meta-strip {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 14px;
    border-top: 1px solid var(--border-subtle);
    background: var(--bg-content);
    font-size: 11.5px;
    color: var(--text-secondary);
  }

  .status-note {
    font-size: 12px;
    color: var(--text-secondary);
    padding: 0 2px;
  }
</style>
