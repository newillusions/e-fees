<script lang="ts">
  import { feesStore, feesError } from '$lib/stores';
  import { pipelineValue } from '$lib/utils/pipelineValue';
  import { formatCurrency } from '$lib/utils/format';

  let { isLoading = false }: { isLoading?: boolean } = $props();

  const pipeline = $derived(pipelineValue($feesStore));
</script>

<div class="pipeline-tiles" data-testid="pipeline-value-tiles">
  {#if isLoading}
    <div class="tile" data-testid="pipeline-loading">Loading pipeline value…</div>
  {:else if $feesError}
    <div class="tile tile-error" role="alert" data-testid="pipeline-error">
      Pipeline value unavailable: {$feesError}
    </div>
  {:else if pipeline.count === 0}
    <div class="tile" data-testid="pipeline-zero">
      <div class="label">Open pipeline</div>
      <div class="value">No open proposals</div>
    </div>
  {:else}
    <div class="tile" data-testid="pipeline-total">
      <div class="label">Open pipeline</div>
      {#each pipeline.totals as t (t.currency)}
        <div class="value">{formatCurrency(t.amount, t.currency)}</div>
      {:else}
        <div class="value muted">No priced proposals</div>
      {/each}
    </div>
    {#each pipeline.byStatus as s (s.status)}
      <div class="tile" data-testid="pipeline-status-{s.status}">
        <div class="label">{s.status} ({s.count})</div>
        {#each s.totals as t (t.currency)}
          <div class="value">{formatCurrency(t.amount, t.currency)}</div>
        {:else}
          <div class="value muted">{s.count === 0 ? 'None' : 'No priced proposals'}</div>
        {/each}
        {#if s.unpriced > 0 && s.totals.length > 0}
          <div class="note">{s.unpriced} unpriced</div>
        {/if}
      </div>
    {/each}
  {/if}
</div>

<style>
  .pipeline-tiles {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 20px;
    margin-top: 20px;
  }
  .tile {
    background: var(--emittiv-darker);
    border: 1px solid var(--emittiv-dark);
    border-radius: 12px;
    padding: 16px 20px;
    min-width: 0;
    grid-column: auto;
  }
  .tile-error {
    grid-column: 1 / -1;
    border-color: var(--color-error, #c0392b);
    color: var(--color-error, #c0392b);
  }
  .label {
    font-size: 14px;
    font-weight: 500;
    color: var(--emittiv-lighter);
    margin-bottom: 6px;
  }
  .value {
    font-size: 20px;
    font-weight: 700;
    color: var(--emittiv-white);
    line-height: 1.3;
  }
  .muted {
    font-size: 14px;
    font-weight: 500;
    color: var(--emittiv-lighter);
  }
  .note {
    font-size: 12px;
    color: var(--emittiv-lighter);
    margin-top: 4px;
  }
  @media (max-width: 768px) {
    .pipeline-tiles {
      grid-template-columns: 1fr;
      gap: 16px;
    }
  }
</style>
