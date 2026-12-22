<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { SAMPLE_FIXTURES, type FixtureRow, type GridCell } from '$lib/fixtureSchedule/model';

  let container: HTMLDivElement;
  let fileInput: HTMLInputElement;
  let grid: { readMatrix(): GridCell[][]; dispose(): void } | null = null;
  let status = $state<'loading' | 'ready' | 'error'>('loading');
  let errorMessage = $state('');
  let notice = $state<{ kind: 'ok' | 'error'; text: string } | null>(null);
  let sheets = $state<string[]>([]);
  let sheetName = $state('');
  let sourceBytes: ArrayBuffer | null = null;
  let sourceFile = $state('');
  let rowCount = $state(SAMPLE_FIXTURES.length);

  async function mountGrid(rows: FixtureRow[]) {
    // Dynamic import keeps Univer (and its CSS) out of the main bundle.
    const { mountFixtureGrid } = await import('$lib/fixtureSchedule/univerGrid');
    grid?.dispose();
    grid = mountFixtureGrid(container, rows);
    rowCount = rows.length;
  }

  onMount(async () => {
    try {
      await mountGrid(SAMPLE_FIXTURES);
      status = 'ready';
    } catch (e) {
      errorMessage = e instanceof Error ? e.message : String(e);
      status = 'error';
    }
  });

  onDestroy(() => grid?.dispose());

  let loadedRows: FixtureRow[] = SAMPLE_FIXTURES;
  let shownSheet = '';

  async function confirmDiscard(): Promise<boolean> {
    const message =
      'The grid has edits (typed Qty / Unit price, changed or added cells). ' +
      'Importing again replaces the grid and discards them. Continue?';
    try {
      const { confirm } = await import('@tauri-apps/plugin-dialog');
      return await confirm(message, { title: 'Discard grid edits?', kind: 'warning' });
    } catch {
      return window.confirm(message);
    }
  }

  // Returns false when the user kept their edits; throws on a bad workbook (grid untouched).
  async function importBytes(bytes: ArrayBuffer, name: string, pickSheet?: string) {
    const { parseScheduleWorkbook } = await import('$lib/fixtureSchedule/importXlsx');
    const { hasUserEdits } = await import('$lib/fixtureSchedule/model');
    const result = await parseScheduleWorkbook(bytes, pickSheet);
    if (grid && hasUserEdits(grid.readMatrix(), loadedRows) && !(await confirmDiscard())) {
      return false;
    }
    await mountGrid(result.rows);
    loadedRows = result.rows;
    sourceBytes = bytes;
    sourceFile = name;
    sheets = result.candidates;
    sheetName = result.sheetName;
    shownSheet = result.sheetName;
    const s = result.skipped;
    notice = {
      kind: 'ok',
      text:
        `Imported ${result.rows.length} fixtures from "${result.sheetName}" in ${name} ` +
        `(skipped ${s.section} section rows, ${s.blank} blank, ${s.noType} without a type). ` +
        `Type Qty and Unit price to price them.`
    };
    return true;
  }

  function importError(e: unknown) {
    notice = {
      kind: 'error',
      text: `Import failed: ${e instanceof Error ? e.message : String(e)}`
    };
  }

  async function onFileChosen(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    try {
      const done = await importBytes(await file.arrayBuffer(), file.name);
      if (!done) notice = { kind: 'ok', text: 'Import cancelled, grid unchanged.' };
    } catch (e) {
      importError(e);
    }
  }

  async function onSheetChange() {
    if (!sourceBytes) return;
    try {
      if (!(await importBytes(sourceBytes, sourceFile, sheetName))) {
        sheetName = shownSheet; // keep the select in step with the grid
        notice = { kind: 'ok', text: 'Sheet change cancelled, grid unchanged.' };
      }
    } catch (e) {
      sheetName = shownSheet;
      importError(e);
    }
  }

  function exportErrorText(e: unknown): string {
    const msg = e instanceof Error ? e.message : String(e);
    // The save panel's own "Replace" can be accepted for an existing file; we never overwrite.
    if (/already exists|File exists/i.test(msg)) {
      return 'File exists - choose a new name. Nothing was saved (existing files are never overwritten).';
    }
    return `Export failed, nothing saved: ${msg}`;
  }

  async function exportXlsx() {
    if (!grid) return;
    try {
      const { buildXlsxBuffer, saveXlsx, suggestFilename } =
        await import('$lib/fixtureSchedule/exportXlsx');
      const buffer = await buildXlsxBuffer(grid.readMatrix());
      const outcome = await saveXlsx(buffer, suggestFilename());
      if (outcome.saved) {
        notice = { kind: 'ok', text: `Saved ${outcome.where} (formulas preserved)` };
      } else if (outcome.reason === 'download-started') {
        notice = { kind: 'ok', text: 'Browser download started (not confirmed saved).' };
      } else {
        notice = { kind: 'ok', text: 'Export cancelled, nothing saved.' };
      }
    } catch (e) {
      notice = { kind: 'error', text: exportErrorText(e) };
    }
  }
</script>

<div class="fixture-grid-page">
  <header class="fixture-grid-header">
    <div>
      <h1>Fixture schedule grid</h1>
      <p class="fixture-grid-note">
        Import an issued Emittiv lighting schedule (.xlsx), then type Qty and Unit price. Line
        totals and the grand total recalculate. Export writes a new .xlsx with formulas; the source
        file is never modified.
      </p>
    </div>
    <div class="fixture-grid-actions">
      <input
        bind:this={fileInput}
        type="file"
        accept=".xlsx"
        class="fixture-grid-file"
        data-testid="fixture-import-input"
        onchange={onFileChosen}
      />
      <button
        class="emittiv-btn"
        data-testid="fixture-import"
        onclick={() => fileInput.click()}
        disabled={status !== 'ready'}
      >
        Import schedule .xlsx
      </button>
      <button
        class="emittiv-btn"
        data-testid="fixture-export"
        onclick={exportXlsx}
        disabled={status !== 'ready'}
      >
        Export to new .xlsx
      </button>
    </div>
  </header>

  {#if sheets.length > 1}
    <label class="fixture-grid-note">
      Sheet:
      <select class="emittiv-select" bind:value={sheetName} onchange={onSheetChange}>
        {#each sheets as name (name)}<option value={name}>{name}</option>{/each}
      </select>
    </label>
  {/if}
  {#if status === 'loading'}<p class="fixture-grid-note">Loading grid...</p>{/if}
  {#if status === 'error'}<p class="fixture-grid-error">Grid failed to load: {errorMessage}</p>{/if}
  {#if notice}
    <p
      class={notice.kind === 'error' ? 'fixture-grid-error' : 'fixture-grid-note'}
      data-testid="fixture-notice"
    >
      {notice.text}
    </p>
  {/if}
  <p class="fixture-grid-note" data-testid="fixture-count">{rowCount} fixtures in grid</p>

  <div class="fixture-grid-host" bind:this={container}></div>
</div>

<style>
  .fixture-grid-page {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 24px;
    height: 100%;
    box-sizing: border-box;
  }
  .fixture-grid-header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
  }
  .fixture-grid-header h1 {
    margin: 0 0 4px;
    color: var(--white);
  }
  .fixture-grid-actions {
    display: flex;
    gap: 8px;
  }
  .fixture-grid-file {
    display: none;
  }
  .fixture-grid-note {
    margin: 0;
    color: var(--lighter);
  }
  .fixture-grid-error {
    margin: 0;
    color: var(--splash);
  }
  .fixture-grid-host {
    flex: 1;
    min-height: 420px;
    border: 1px solid var(--dark);
    background: var(--white);
  }
</style>
