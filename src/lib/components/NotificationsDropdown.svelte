<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import { feesStore, companiesStore } from '$lib/stores';
  import { extractId, findEntityById, getEntityDisplayName } from '$lib/utils';
  import { followUpDue } from '$lib/utils/followUp';
  import type { Fee } from '../../types/database';
  import type { UnknownSurrealThing } from '../../types';

  let {
    isOpen = $bindable(false),
    thresholdDays = 14,
    expiryWindowDays = 7,
    today = new Date()
  }: {
    isOpen?: boolean;
    thresholdDays?: number;
    expiryWindowDays?: number;
    today?: string | Date;
  } = $props();

  const MS_PER_DAY = 86_400_000;

  function dayNumber(value: string | Date): number | null {
    const ms =
      typeof value === 'string'
        ? new Date(value.slice(0, 10)).getTime()
        : Date.UTC(value.getUTCFullYear(), value.getUTCMonth(), value.getUTCDate());
    return Number.isNaN(ms) ? null : Math.floor(ms / MS_PER_DAY);
  }

  /** Open proposals (Sent/Negotiation) whose valid_until falls within [today, today + window]. */
  function expiringSoon(fees: Fee[], now: string | Date, windowDays: number) {
    const todayDay = dayNumber(now);
    if (todayDay === null) return [];
    const out: { fee: Fee; left: number }[] = [];
    for (const fee of fees) {
      if (fee.status !== 'Sent' && fee.status !== 'Negotiation') continue;
      if (!fee.valid_until) continue;
      const day = dayNumber(fee.valid_until);
      if (day === null) continue;
      const left = day - todayDay;
      if (left >= 0 && left <= windowDays) out.push({ fee, left });
    }
    return out.sort((a, b) => a.left - b.left);
  }

  function getCompanyName(companyId: UnknownSurrealThing): string {
    const company = findEntityById($companiesStore, companyId);
    return getEntityDisplayName(company) || 'Unknown Company';
  }

  const followUps = $derived(followUpDue($feesStore, today, thresholdDays));
  const expiring = $derived(expiringSoon($feesStore, today, expiryWindowDays));
  const totalCount = $derived(followUps.length + expiring.length);

  // Close dropdown when clicking outside
  function handleClickOutside(event: MouseEvent) {
    const target = event.target as HTMLElement;
    if (isOpen && !target.closest('.notifications-container')) {
      isOpen = false;
    }
  }

  onMount(() => {
    document.addEventListener('click', handleClickOutside);
    return () => {
      document.removeEventListener('click', handleClickOutside);
    };
  });

  onDestroy(() => {
    document.removeEventListener('click', handleClickOutside);
  });
</script>

<div class="notifications-container">
  <!-- Bell Button -->
  <button
    class="notification-button"
    on:click|stopPropagation={() => (isOpen = !isOpen)}
    aria-label="Notifications"
    aria-expanded={isOpen}
  >
    <svg class="w-5 h-5" fill="none" stroke="currentColor" viewBox="0 0 24 24">
      <path
        stroke-linecap="round"
        stroke-linejoin="round"
        stroke-width="2"
        d="M15 17h5l-1.405-1.405A2.032 2.032 0 0118 14.158V11a6.002 6.002 0 00-4-5.659V5a2 2 0 10-4 0v.341C7.67 6.165 6 8.388 6 11v3.159c0 .538-.214 1.055-.595 1.436L4 17h5m6 0v1a3 3 0 11-6 0v-1m6 0H9"
      />
    </svg>
    {#if totalCount > 0}
      <span class="badge" data-testid="notifications-badge">{totalCount}</span>
    {/if}
  </button>

  <!-- Dropdown -->
  {#if isOpen}
    <div class="dropdown">
      <div class="dropdown-header">
        <h3 class="dropdown-title">Notifications</h3>
      </div>

      <div class="dropdown-content">
        {#if totalCount === 0}
          <div class="empty-state">
            <p class="empty-title">All caught up</p>
            <p class="empty-text">No follow-ups due and no proposals expiring within {expiryWindowDays} days.</p>
          </div>
        {:else}
          {#if followUps.length > 0}
            <h4 class="group-title">Follow-ups due ({followUps.length})</h4>
            <ul class="list">
              {#each followUps as fee (String(extractId(fee.id)))}
                <li>
                  <a class="item" href="#/proposals/{extractId(fee.id)}">
                    <span class="company">{getCompanyName(fee.company_id)}</span>
                    <span class="fee-number">{fee.number}</span>
                    <span class="meta">{(dayNumber(today) ?? 0) - (dayNumber(fee.sent_at!) ?? 0)} days waiting</span>
                  </a>
                </li>
              {/each}
            </ul>
          {/if}
          {#if expiring.length > 0}
            <h4 class="group-title">Expiring within {expiryWindowDays} days ({expiring.length})</h4>
            <ul class="list">
              {#each expiring as { fee, left } (String(extractId(fee.id)))}
                <li>
                  <a class="item" href="#/proposals/{extractId(fee.id)}">
                    <span class="company">{getCompanyName(fee.company_id)}</span>
                    <span class="fee-number">{fee.number}</span>
                    <span class="meta">{left === 0 ? 'expires today' : `expires in ${left} day${left === 1 ? '' : 's'}`}</span>
                  </a>
                </li>
              {/each}
            </ul>
          {/if}
        {/if}
      </div>
    </div>
  {/if}
</div>

<style>
  .notifications-container {
    position: relative;
  }

  .notification-button {
    position: relative;
    padding: 4px;
    border-radius: 8px;
    transition: all 200ms cubic-bezier(0.4, 0, 0.2, 1);
    color: var(--emittiv-light);
    background: transparent;
    border: none;
    cursor: pointer;
  }

  .notification-button:hover {
    background-color: var(--emittiv-darker);
    color: var(--emittiv-white);
    transform: translateY(-1px);
  }

  .dropdown {
    position: absolute;
    top: calc(100% + 8px);
    right: 0;
    width: 300px;
    background: var(--emittiv-darker);
    border: 1px solid var(--emittiv-dark);
    border-radius: 12px;
    box-shadow: 0 20px 40px rgba(0, 0, 0, 0.4);
    display: flex;
    flex-direction: column;
    z-index: 1000;
    overflow: hidden;
  }

  .dropdown-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px;
    border-bottom: 1px solid var(--emittiv-dark);
  }

  .dropdown-title {
    font-size: 14px;
    font-weight: 600;
    color: var(--emittiv-white);
    margin: 0;
  }

  .dropdown-content {
    padding: 16px;
    max-height: 420px;
    overflow-y: auto;
  }

  .badge {
    position: absolute;
    top: -4px;
    right: -4px;
    min-width: 16px;
    height: 16px;
    padding: 0 4px;
    border-radius: 8px;
    background: var(--emittiv-splash);
    color: var(--emittiv-black);
    font-size: 10px;
    font-weight: 700;
    line-height: 16px;
    text-align: center;
  }

  .group-title {
    font-size: 12px;
    font-weight: 600;
    color: var(--emittiv-lighter);
    margin: 0 0 8px 0;
  }

  .list {
    list-style: none;
    margin: 0 0 16px 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .item {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 2px 12px;
    padding: 8px 12px;
    background: var(--emittiv-black);
    border: 1px solid var(--emittiv-dark);
    border-radius: 8px;
    text-decoration: none;
    color: var(--emittiv-light);
    font-size: 12px;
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
  }

  .meta {
    grid-column: 1 / -1;
    color: var(--color-warning);
    font-weight: 600;
  }

  .empty-state {
    text-align: center;
  }

  .empty-title {
    font-size: 14px;
    font-weight: 600;
    color: var(--emittiv-lighter);
    margin: 0 0 8px 0;
  }

  .empty-text {
    font-size: 12px;
    color: var(--emittiv-light);
    margin: 0;
    line-height: 1.5;
  }
</style>
