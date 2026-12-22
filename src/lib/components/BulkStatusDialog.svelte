<script lang="ts">
  import BaseModal from './BaseModal.svelte';
  import { LOSS_STATUSES } from '$lib/utils/lossReason';
  import {
    planBulkStatusChange,
    runBulkStatusChange,
    undoBatch,
    type BatchResult,
    type BulkDeps,
    type PlanRow
  } from '$lib/services/bulkStatusChange';
  import { SvelteSet } from 'svelte/reactivity';
  import { untrack } from 'svelte';
  import type { Fee, Project } from '../../types';

  let {
    isOpen = $bindable(false),
    projects = [],
    newStatus = '',
    fees = [],
    deps,
    onclose
  }: {
    isOpen?: boolean;
    projects?: Project[];
    newStatus?: string;
    fees?: Fee[];
    deps: BulkDeps;
    onclose?: () => void;
  } = $props();

  type Phase = 'planning' | 'review' | 'running' | 'result';
  let phase = $state<Phase>('planning');
  let rows = $state<PlanRow[]>([]);
  let unticked = new SvelteSet<string>();
  let note = $state('');
  let lossReason = $state('');
  let progress = $state({ done: 0, total: 0 });
  let result = $state<BatchResult | null>(null);
  let undone = $state<BatchResult | null>(null);
  let busy = $state(false);
  let planError = $state('');

  const asksReason = $derived((LOSS_STATUSES as readonly string[]).includes(newStatus));
  const okRows = $derived(rows.filter(r => !r.blockedReason));
  const blockedRows = $derived(rows.filter(r => r.blockedReason));
  const willChange = $derived(okRows.filter(r => !unticked.has(r.number)));

  // Plan once each time the dialog opens. Everything but isOpen is read untracked:
  // the stores change while a batch runs and must not restart the plan.
  $effect(() => {
    if (!isOpen) return;
    untrack(() => {
      phase = 'planning';
      result = null;
      undone = null;
      note = '';
      lossReason = '';
      unticked.clear();
      planError = '';
      planBulkStatusChange(projects, newStatus, fees, deps)
        .then(r => {
          rows = r;
          // Projects with no folder change status only; they start unticked.
          for (const row of r) if (row.statusOnly) unticked.add(row.number);
          phase = 'review';
        })
        .catch(e => {
          planError = e instanceof Error ? e.message : String(e);
          phase = 'review';
        });
    });
  });

  function toggle(num: string) {
    if (unticked.has(num)) unticked.delete(num);
    else unticked.add(num);
  }

  async function run() {
    busy = true;
    phase = 'running';
    progress = { done: 0, total: rows.length };
    try {
      result = await runBulkStatusChange(
        rows,
        {
          batchId: `bulk-${Date.now()}`,
          note,
          lossReason: asksReason ? lossReason : undefined,
          excluded: new Set(unticked)
        },
        deps,
        (done, total) => (progress = { done, total })
      );
    } catch (e) {
      planError = e instanceof Error ? e.message : String(e);
    } finally {
      phase = 'result';
      busy = false;
    }
  }

  async function undo() {
    if (!result) return;
    busy = true;
    try {
      undone = await undoBatch(result, deps);
    } catch (e) {
      planError = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  function close() {
    if (busy) return;
    isOpen = false;
    onclose?.();
  }

  const count = (r: BatchResult | null, state: string) =>
    r ? r.results.filter(x => x.state === state).length : 0;
</script>

<BaseModal {isOpen} title="Change status to {newStatus}" size="xl" onclose={close}>
  <div class="bulk-status" data-testid="bulk-status-dialog">
    {#if phase === 'planning'}
      <p class="bulk-status__hint">Checking {projects.length} projects and their folders...</p>
    {:else if phase === 'review'}
      {#if planError}
        <div class="emittiv-alert emittiv-alert--error">{planError}</div>
      {/if}
      <p class="bulk-status__summary" aria-live="polite">
        <strong>{willChange.length}</strong> will change,
        <strong>{blockedRows.length}</strong> cannot change,
        <strong>{okRows.length - willChange.length}</strong> unticked.
      </p>
      <div class="bulk-status__list" role="group" aria-label="Projects to change">
        {#each rows as row (row.key)}
          <label class="bulk-status__row" class:bulk-status__row--blocked={row.blockedReason}>
            <input
              type="checkbox"
              class="emittiv-checkbox"
              checked={!row.blockedReason && !unticked.has(row.number)}
              disabled={!!row.blockedReason}
              onchange={() => toggle(row.number)}
              aria-label="Change {row.number} {row.name}"
            />
            <span class="bulk-status__name">
              <strong>{row.number}</strong>
              {row.name}
            </span>
            <span class="bulk-status__change">{row.oldStatus} &rarr; {row.newStatus}</span>
            <span class="bulk-status__detail">
              {#if row.blockedReason}
                <span class="bulk-status__blocked">Cannot change: {row.blockedReason}</span>
              {:else}
                {#if row.statusOnly}
                  No folder found, status only
                {:else if row.folder?.outcome === 'move'}
                  Folder {row.folder.from_dir} &rarr; {row.folder.to_dir}
                {:else}
                  Folder stays in {row.folder?.from_dir ?? 'place'}
                {/if}
                {#if row.fees.length > 0}
                  <br />
                  {row.fees.length} proposal{row.fees.length === 1 ? '' : 's'} &rarr; {row.fees[0]
                    .newStatus}{#if row.fees.some(f => f.locked)}
                    ({row.fees.filter(f => f.locked).length} locked, status only){/if}
                {/if}
              {/if}
            </span>
          </label>
        {/each}
      </div>

      {#if asksReason}
        <label class="bulk-status__field">
          <span
            >Reason for {newStatus === 'Lost' ? 'loss' : 'no response'} (all selected, optional)</span
          >
          <input class="emittiv-search-input" maxlength="500" bind:value={lossReason} />
        </label>
      {/if}
      <label class="bulk-status__field">
        <span>Note for each project's activity log (optional)</span>
        <input class="emittiv-search-input" maxlength="500" bind:value={note} />
      </label>

      <div class="bulk-status__actions">
        <button class="emittiv-btn emittiv-btn--sm emittiv-btn--secondary" onclick={close}
          >Cancel</button
        >
        <button
          class="emittiv-btn emittiv-btn--sm emittiv-btn--primary"
          disabled={willChange.length === 0}
          onclick={run}
        >
          Change {willChange.length} project{willChange.length === 1 ? '' : 's'} to {newStatus}
        </button>
      </div>
    {:else if phase === 'running'}
      <p class="bulk-status__summary" role="status" aria-live="polite">
        Working: {progress.done} of {progress.total}
      </p>
      <progress max={progress.total} value={progress.done} style="width: 100%"></progress>
    {:else if !result}
      <div class="emittiv-alert emittiv-alert--error">
        The batch stopped unexpectedly: {planError}. Check each project before trying again.
      </div>
      <div class="bulk-status__actions">
        <button class="emittiv-btn emittiv-btn--sm emittiv-btn--primary" onclick={close}
          >Done</button
        >
      </div>
    {:else}
      {#if planError}
        <div class="emittiv-alert emittiv-alert--error">{planError}</div>
      {/if}
      <p class="bulk-status__summary" role="status" aria-live="polite">
        {#if undone}
          Undone: <strong>{count(undone, 'changed')}</strong> restored,
          <strong>{count(undone, 'failed')}</strong> not restored.
        {:else}
          <strong>{count(result, 'changed')}</strong> changed,
          <strong>{count(result, 'failed')}</strong> failed,
          <strong>{count(result, 'blocked')}</strong> could not change,
          <strong>{count(result, 'skipped')}</strong> unticked.
        {/if}
      </p>
      <ul class="bulk-status__results">
        {#each (undone ?? result).results.filter(r => r.state !== 'skipped') as r (r.key)}
          <li class="bulk-status__result bulk-status__result--{r.state}">
            <strong>{r.number}</strong>
            {r.name}: {r.state === 'changed' ? r.message : `${r.state} - ${r.message}`}
            {#each r.warnings as w (w)}<br /><em>{w}</em>{/each}
          </li>
        {/each}
      </ul>
      <div class="bulk-status__actions">
        {#if !undone && count(result, 'changed') > 0}
          <button
            class="emittiv-btn emittiv-btn--sm emittiv-btn--secondary"
            disabled={busy}
            onclick={undo}
          >
            Undo this batch
          </button>
        {/if}
        <button class="emittiv-btn emittiv-btn--sm emittiv-btn--primary" onclick={close}
          >Done</button
        >
      </div>
    {/if}
  </div>
</BaseModal>

<style>
  .bulk-status {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .bulk-status__list {
    max-height: 360px;
    overflow-y: auto;
    border: 1px solid var(--color-border, #666);
    border-radius: 4px;
  }
  .bulk-status__row {
    display: grid;
    grid-template-columns: 24px 2fr 1.2fr 2fr;
    gap: 8px;
    align-items: start;
    padding: 6px 8px;
    border-bottom: 1px solid var(--color-border, #333);
    font-size: 13px;
  }
  .bulk-status__row--blocked {
    opacity: 0.75;
  }
  .bulk-status__blocked {
    color: var(--color-warning, #f90);
  }
  .bulk-status__field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 13px;
  }
  .bulk-status__actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .bulk-status__results {
    list-style: none;
    padding: 0;
    margin: 0;
    max-height: 360px;
    overflow-y: auto;
    font-size: 13px;
  }
  .bulk-status__result {
    padding: 4px 0;
    border-bottom: 1px solid var(--color-border, #333);
  }
  .bulk-status__result--failed,
  .bulk-status__result--blocked {
    color: var(--color-warning, #f90);
  }
</style>
