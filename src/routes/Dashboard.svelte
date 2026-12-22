<script lang="ts">
  import Card from '$lib/components/Card.svelte';
  import LoadingSkeleton from '$lib/components/LoadingSkeleton.svelte';
  import QuickActions from '$lib/components/dashboard/QuickActions.svelte';
  import ActivityFeed from '$lib/components/dashboard/ActivityFeed.svelte';
  import PipelineValueTiles from '$lib/components/dashboard/PipelineValueTiles.svelte';
  import NeedsFollowUp from '$lib/components/dashboard/NeedsFollowUp.svelte';
  import PendingProposals from '$lib/components/dashboard/PendingProposals.svelte';
  import NewProjectModal from '$lib/components/NewProjectModal.svelte';
  import ProposalModal from '$lib/components/ProposalModal.svelte';
  import CompanyModal from '$lib/components/CompanyModal.svelte';
  import ActivityLogModal from '$lib/components/ActivityLogModal.svelte';
  import { loadAllData, isLoadingStore } from '$lib/stores';
  import { invoke } from '@tauri-apps/api/core';
  import { logApiError } from '$lib/services/logger';
  import { onMount } from 'svelte';
  import { push } from 'svelte-spa-router';

  // Statistics from backend (efficient COUNT queries)
  interface DashboardStats {
    totalProjects: number;
    activeFees: number;
    totalCompanies: number;
    totalContacts: number;
    totalFees: number;
  }

  let stats = $state<DashboardStats>({
    totalProjects: 0,
    activeFees: 0,
    totalCompanies: 0,
    totalContacts: 0,
    totalFees: 0
  });
  let isLoadingStats = $state(true);
  // Distinguishes "genuinely zero" from "failed to load" - without this, a
  // transient DB/IPC error on mount silently rendered every stat card as 0
  // (e.g. "Active Proposals: 0") with no indication anything went wrong.
  let statsError = $state('');

  // Modal handling
  let showProjectModal = $state(false);
  let showFeeModal = $state(false);
  let showCompanyModal = $state(false);
  let showActivityLogModal = $state(false);

  // Load stats from backend using efficient COUNT queries
  async function loadStats() {
    isLoadingStats = true;
    try {
      const result = await invoke<typeof stats>('get_stats');
      stats = result;
      statsError = '';
    } catch (error) {
      logApiError('load stats', error as Error);
      statsError = 'Failed to load statistics - the counts below may be stale or wrong.';
    } finally {
      isLoadingStats = false;
    }
  }

  onMount(() => {
    loadStats();
    loadAllData(); // Load data for ActivityFeed and PendingProposals
  });

  function handleModalOpen(data: { type: 'project' | 'fee' | 'company' }) {
    switch (data.type) {
      case 'project':
        showProjectModal = true;
        break;
      case 'fee':
        showFeeModal = true;
        break;
      case 'company':
        showCompanyModal = true;
        break;
    }
  }

  // Type for stat cards with proper key typing
  interface StatCard {
    title: string;
    key: keyof DashboardStats;
    icon: string;
    color: string;
    route: string;
  }

  const statCards: StatCard[] = [
    {
      title: 'Total Projects',
      key: 'totalProjects',
      icon: 'M19 11H5m14 0a2 2 0 012 2v6a2 2 0 01-2 2H5a2 2 0 01-2-2v-6a2 2 0 012-2m14 0V9a2 2 0 00-2-2M5 11V9a2 2 0 012-2m0 0V5a2 2 0 012-2h6a2 2 0 012 2v2M7 7h10',
      color: 'text-info',
      route: '/projects'
    },
    {
      title: 'Active Proposals',
      key: 'activeFees',
      icon: 'M9 12h6m-6 4h6m2 5H7a2 2 0 01-2-2V5a2 2 0 012-2h5.586a1 1 0 01.707.293l5.414 5.414a1 1 0 01.293.707V19a2 2 0 01-2 2z',
      color: 'status-connected',
      route: '/proposals'
    },
    {
      title: 'Companies',
      key: 'totalCompanies',
      icon: 'M19 21V5a2 2 0 00-2-2H7a2 2 0 00-2 2v16m14 0h2m-2 0h-5m-9 0H3m2 0h5M9 7h1m-1 4h1m4-4h1m-1 4h1m-5 10v-5a1 1 0 011-1h2a1 1 0 011 1v5m-4 0h4',
      color: 'text-success',
      route: '/companies'
    },
    {
      title: 'Contacts',
      key: 'totalContacts',
      icon: 'M12 4.354a4 4 0 110 5.292M15 21H3v-1a6 6 0 0112 0v1zm0 0h6v-1a6 6 0 00-9-5.197M13 7a4 4 0 11-8 0 4 4 0 018 0z',
      color: 'text-contacts',
      route: '/contacts'
    }
  ];

  function handleStatCardClick(route: string) {
    push(route);
  }
</script>

<div class="dashboard-scroll-wrapper">
  <div class="dashboard-container">
    <!-- Quick Actions -->
    <section class="dashboard-section">
      <QuickActions onopenModal={handleModalOpen} />
    </section>

    <!-- Stats Grid -->
    <section class="dashboard-section">
      {#if statsError}
        <div class="emittiv-alert emittiv-alert--error" style="margin-bottom: 12px;">
          {statsError}
          <button type="button" class="emittiv-link" on:click={loadStats} style="margin-left: 8px;">
            Retry
          </button>
        </div>
      {/if}
      <div class="stats-grid">
        {#each statCards as card}
          <div
            class="stat-card"
            on:click={() => handleStatCardClick(card.route)}
            on:keydown={e => e.key === 'Enter' && handleStatCardClick(card.route)}
            role="button"
            tabindex="0"
          >
            {#if isLoadingStats}
              <div class="stat-card-content">
                <div class="stat-icon skeleton-icon"></div>
                <div class="stat-info">
                  <div class="skeleton-number"></div>
                  <div class="skeleton-label"></div>
                </div>
              </div>
            {:else}
              <div class="stat-card-content">
                <div class="stat-icon">
                  <svg class={card.color} fill="none" stroke="currentColor" viewBox="0 0 24 24">
                    <path
                      stroke-linecap="round"
                      stroke-linejoin="round"
                      stroke-width="2"
                      d={card.icon}
                    />
                  </svg>
                </div>
                <div class="stat-info">
                  <div class="stat-number">{stats[card.key]}</div>
                  <div class="stat-label">{card.title}</div>
                </div>
              </div>
            {/if}
          </div>
        {/each}
      </div>
      <PipelineValueTiles isLoading={$isLoadingStore} />
    </section>

    <!-- Content Grid -->
    <section class="dashboard-section">
      <div class="content-grid">
        <div class="content-panel">
          <ActivityFeed
            isLoading={$isLoadingStore}
            onviewAll={() => (showActivityLogModal = true)}
          />
        </div>

        <div class="content-panel">
          <PendingProposals isLoading={$isLoadingStore} />
        </div>
      </div>
    </section>

    <section class="dashboard-section">
      <NeedsFollowUp isLoading={$isLoadingStore} />
    </section>
  </div>
</div>

<!-- Real Modal Components -->
<NewProjectModal
  isOpen={showProjectModal}
  mode="create"
  onclose={() => (showProjectModal = false)}
/>

<ProposalModal
  isOpen={showFeeModal}
  mode="create"
  proposal={null}
  onclose={() => (showFeeModal = false)}
/>

<CompanyModal
  isOpen={showCompanyModal}
  mode="create"
  company={null}
  onclose={() => (showCompanyModal = false)}
/>

<ActivityLogModal isOpen={showActivityLogModal} onclose={() => (showActivityLogModal = false)} />

<style>
  .dashboard-scroll-wrapper {
    height: calc(100vh - 80px); /* Account for header */
    overflow-y: auto;
    overflow-x: hidden;
  }

  .dashboard-container {
    max-width: 1400px;
    margin: 0 auto;
    padding: 24px;
  }

  .dashboard-section {
    margin-bottom: 32px;
  }

  .stats-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 20px;
  }

  .stat-card {
    background: var(--emittiv-darker);
    border: 1px solid var(--emittiv-dark);
    border-radius: 12px;
    padding: 20px;
    transition: all 300ms cubic-bezier(0.4, 0, 0.2, 1);
    cursor: pointer;
    min-width: 0;
    min-height: 88px; /* Fixed height to prevent layout shift */
  }

  .stat-card:hover {
    border-color: var(--emittiv-light);
    transform: translateY(-2px);
    box-shadow: 0 8px 24px rgba(255, 153, 0, 0.1);
  }

  .stat-card:focus {
    outline: none;
    border-color: var(--emittiv-splash);
    box-shadow: 0 0 0 2px rgba(255, 153, 0, 0.2);
  }

  .stat-card-content {
    display: flex;
    align-items: center;
    gap: 16px;
  }

  .stat-icon {
    width: 48px;
    height: 48px;
    padding: 12px;
    background: rgba(255, 153, 0, 0.1);
    border-radius: 8px;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .stat-icon svg {
    width: 24px;
    height: 24px;
  }

  .text-info {
    color: var(--color-info);
  }
  .text-success {
    color: var(--color-success);
  }
  .text-contacts {
    color: var(--color-stat-contacts);
  }

  .stat-info {
    flex: 1;
  }

  .stat-number {
    font-size: 28px;
    font-weight: 700;
    color: var(--emittiv-white);
    line-height: 1;
    margin-bottom: 4px;
  }

  .stat-label {
    font-size: 14px;
    font-weight: 500;
    color: var(--emittiv-lighter);
    line-height: 1.2;
  }

  /* Skeleton styles matching actual content dimensions */
  .skeleton-icon {
    background: rgba(255, 255, 255, 0.1);
    animation: pulse 2s cubic-bezier(0.4, 0, 0.6, 1) infinite;
  }

  .skeleton-number {
    height: 28px;
    width: 60%;
    background: rgba(255, 255, 255, 0.1);
    border-radius: 4px;
    margin-bottom: 4px;
    animation: pulse 2s cubic-bezier(0.4, 0, 0.6, 1) infinite;
  }

  .skeleton-label {
    height: 17px;
    width: 80%;
    background: rgba(255, 255, 255, 0.1);
    border-radius: 4px;
    animation: pulse 2s cubic-bezier(0.4, 0, 0.6, 1) infinite;
  }

  @keyframes pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.5;
    }
  }

  .content-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 24px;
    align-items: stretch;
  }

  .content-panel {
    min-height: 400px;
    display: flex;
    flex-direction: column;
  }

  /* Ensure child components fill the panel */
  .content-panel > :global(*) {
    flex: 1;
  }

  @media (max-width: 1024px) {
    .content-grid {
      grid-template-columns: 1fr;
      gap: 20px;
    }
  }

  @media (max-width: 768px) {
    .dashboard-container {
      padding: 16px;
    }

    .dashboard-section {
      margin-bottom: 24px;
    }

    .stats-grid {
      grid-template-columns: 1fr;
      gap: 16px;
    }

    .stat-card {
      padding: 16px;
    }

    .stat-number {
      font-size: 24px;
    }
  }
</style>
