<script lang="ts">
  import { feesStore, companiesStore } from '$lib/stores';
  import { extractId, findEntityById, getEntityDisplayName } from '$lib/utils';
  import { followUpDue } from '$lib/utils/followUp';
  import LoadingSkeleton from '$lib/components/LoadingSkeleton.svelte';
  import type { UnknownSurrealThing } from '../../../types';

  let {
    isLoading = false,
    thresholdDays = 14,
    today = new Date()
  }: {
    isLoading?: boolean;
    thresholdDays?: number;
    today?: string | Date;
  } = $props();

  const MS_PER_DAY = 86_400_000;

  function dayNumber(value: string | Date): number {
    const ms =
      typeof value === 'string'
        ? new Date(value.slice(0, 10)).getTime()
        : Date.UTC(value.getUTCFullYear(), value.getUTCMonth(), value.getUTCDate());
    return Math.floor(ms / MS_PER_DAY);
  }

  function getCompanyName(companyId: UnknownSurrealThing): string {
    const company = findEntityById($companiesStore, companyId);
    return getEntityDisplayName(company) || 'Unknown Company';
  }

  const dueFees = $derived(followUpDue($feesStore, today, thresholdDays));
</script>

<div class="needs-follow-up" data-testid="needs-follow-up">
  <div class="header">
    <h2 class="section-title">Needs follow-up</h2>
    {#if !isLoading && dueFees.length > 0}
      <span class="count">{dueFees.length}</span>
    {/if}
  </div>

  <div class="content">
    {#if isLoading}
      <LoadingSkeleton rows={3} />
    {:else if dueFees.length > 0}
      <ul class="list">
        {#each dueFees as fee (String(extractId(fee.id)))}
          {@const days = dayNumber(today) - dayNumber(fee.sent_at!)}
          <li>
            <a class="item" href="#/proposals/{extractId(fee.id)}">
              <span class="company">{getCompanyName(fee.company_id)}</span>
              <span class="fee-number">{fee.number}</span>
              <span class="days">{days} days waiting</span>
            </a>
          </li>
        {/each}
      </ul>
    {:else}
      <div class="empty-state">
        <p class="empty-message">No proposals need follow-up</p>
        <p class="empty-subtitle">Nothing has been waiting longer than {thresholdDays} days</p>
      </div>
    {/if}
  </div>
</div>

<style>
  .needs-follow-up {
    background: var(--emittiv-darker);
    border: 1px solid var(--emittiv-dark);
    border-radius: 16px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .header {
    padding: 24px 24px 0 24px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 20px;
  }
  .section-title {
    font-family: Ubuntu, sans-serif;
    font-size: 20px;
    font-weight: 600;
    color: var(--emittiv-white);
    margin: 0;
  }
  .count {
    font-size: 16px;
    font-weight: 600;
    color: var(--emittiv-splash);
  }
  .content {
    padding: 0 24px 24px 24px;
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .item {
    display: grid;
    grid-template-columns: 1fr auto auto;
    gap: 16px;
    align-items: center;
    padding: 12px 16px;
    background: var(--emittiv-black);
    border: 1px solid var(--emittiv-dark);
    border-radius: 12px;
    text-decoration: none;
    color: var(--emittiv-light);
  }
  .item:hover,
  .item:focus {
    border-color: var(--emittiv-splash);
  }
  .company {
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .fee-number {
    color: var(--emittiv-white);
    font-weight: 600;
    font-size: 13px;
  }
  .days {
    color: var(--color-warning);
    font-size: 13px;
    font-weight: 600;
    white-space: nowrap;
  }
  .empty-state {
    text-align: center;
    padding: 24px;
  }
  .empty-message {
    color: var(--emittiv-light);
    font-size: 14px;
    margin: 0 0 4px 0;
  }
  .empty-subtitle {
    color: var(--emittiv-lighter);
    font-size: 12px;
    margin: 0;
  }
</style>
