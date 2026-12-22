<script lang="ts">
  import Card from '$lib/components/Card.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import ProjectModal from '$lib/components/ProjectModal.svelte';
  import NewProjectModal from '$lib/components/NewProjectModal.svelte';
  import ListCard from '$lib/components/ListCard.svelte';
  import ResultsCounter from '$lib/components/ResultsCounter.svelte';
  import ActionButton from '$lib/components/ActionButton.svelte';
  import StatusBadge from '$lib/components/StatusBadge.svelte';
  import ProjectCard from '$lib/components/ProjectCard.svelte';
  import ProjectDetail from '$lib/components/ProjectDetail.svelte';
  import BulkActionBar from '$lib/components/BulkActionBar.svelte';
  import ProjectBoard from '$lib/components/ProjectBoard.svelte';
  import BulkStatusDialog from '$lib/components/BulkStatusDialog.svelte';
  import { createBulkDeps } from '$lib/services/bulkStatusDeps';
  import { projectListState } from '$lib/stores/projectListState';
  import { applyProjectListFilters } from '$lib/utils/projectListFilters';
  import { loadAllPages } from '$lib/utils/loadAllPages';
  import { get } from 'svelte/store';
  import { createCompanyLookup } from '$lib/utils/companyLookup';
  import { paginatedProjectsStore, projectsActions, companiesStore, feesStore } from '$lib/stores';
  import type { PaginatedStoreState } from '$lib/stores/pagination';
  import { settingsStore, settingsActions } from '$lib/stores/settings';
  import { openFolderInExplorer, getFees } from '$lib/api';
  import { logger, logApiError } from '$lib/services/logger';
  import StatusChips from '$lib/components/StatusChips.svelte';
  import DateRangeFilter from '$lib/components/DateRangeFilter.svelte';
  import {
    createFilterFunction,
    getUniqueFieldValues,
    hasActiveFilters,
    clearAllFilters
  } from '$lib/utils/filters';
  import type { AdvancedFilters } from '$lib/utils/filters';
  import { getFolderForStatus } from '$lib/api/folderManagement';
  import { createProjectFilterConfig } from '$lib/utils/search';
  import { extractIdFromRelation } from '$lib/utils/surrealdb';
  import { PROJECT_STATUSES, ACTIVE_PROJECT_STATUSES } from '$lib/constants';
  import type { Project, Fee } from '../types';
  import { MARGIN_STATUSES, projectedMargin } from '$lib/utils/margin';
  import { onMount, onDestroy } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';

  // Modal states
  let showProjectModal = $state(false);
  let showNewProjectModal = $state(false);
  let projectModalMode: 'create' | 'edit' = $state('create');
  let isProjectDetailOpen = $state(false);
  let selectedProject: Project | null = $state(null);

  // Filter states
  const saved = get(projectListState);
  let searchQuery = $state(saved.searchQuery);
  let filters = $state({
    country: saved.country,
    city: saved.city
  });

  // Advanced filter states
  let statusSelected = $state<Set<string>>(new SvelteSet(saved.statuses));
  let dateFrom = $state(saved.dateFrom);
  let dateTo = $state(saved.dateTo);
  let clientFilter = $state(saved.client);
  let yearFilter = $state(saved.year);
  let idleDays = $state(saved.idleDays);
  let sortMode = $state<'' | 'activity-asc' | 'activity-desc'>(saved.sort);

  // Keep the filters while the user works elsewhere
  $effect(() => {
    projectListState.set({
      searchQuery,
      country: filters.country,
      city: filters.city,
      statuses: [...statusSelected],
      dateFrom,
      dateTo,
      client: clientFilter,
      year: yearFilter,
      idleDays,
      sort: sortMode
    });
  });

  // View mode: list (default) or board (one column per status)
  let viewMode = $state<'list' | 'board'>('list');
  const companyLookup = $derived(createCompanyLookup($companiesStore));

  // Bulk selection state
  let selectedIds: Set<string> = $state(new SvelteSet());
  let selectMode = $state(false);

  // Inline folder error state
  let folderError = $state('');

  // Inline bulk-action error/warning state (surfaced above the Bulk Action Bar)
  let bulkActionError = $state('');

  function showBulkActionError(message: string) {
    bulkActionError = message;
    setTimeout(() => (bulkActionError = ''), 6000);
  }

  function toggleSelect(id: string) {
    const next = new SvelteSet(selectedIds);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    selectedIds = next;
    if (next.size === 0) selectMode = false;
  }

  function clearSelection() {
    selectedIds = new SvelteSet();
    selectMode = false;
  }

  async function handleBulkDelete() {
    const ids = [...selectedIds];
    try {
      const { requested, applied } = await projectsActions.bulkDelete(ids);
      clearSelection();
      if (applied < requested) {
        showBulkActionError(
          `Deleted ${applied} of ${requested} selected projects - the rest may have already been removed. Refresh to verify.`
        );
      }
    } catch (e) {
      logApiError('bulk delete projects', e as Error);
      showBulkActionError('Bulk delete failed - no projects were deleted. Please try again.');
    }
  }

  // Bulk status change: opens the review dialog (see BulkStatusDialog)
  let bulkDialogOpen = $state(false);
  let bulkTargetStatus = $state('');
  const bulkDeps = createBulkDeps(key =>
    projects.find(p => extractIdFromRelation(p.id || '') === key)
  );
  let bulkProjects = $state<Project[]>([]);

  function handleBulkStatusChange(status: string) {
    bulkTargetStatus = status;
    bulkProjects = projects.filter(p => selectedIds.has(extractIdFromRelation(p.id || '')));
    bulkDialogOpen = true;
  }

  function handleBulkDialogClosed() {
    clearSelection();
  }

  // Select every project the current filter shows. With pages still unloaded the
  // filter only sees the loaded ones, so load them all first and say so if that fails.
  let loadingAll = $state(false);
  async function selectAllFiltered() {
    if (paginatedProjectsStore.actions.getState().pagination.hasMore) {
      loadingAll = true;
      const r = await loadAllPages(paginatedProjectsStore.actions);
      loadingAll = false;
      if (!r.complete) {
        deselectedNotice = `Only ${projects.length} of ${totalRecords} projects could be loaded, so "select all" covers just those.`;
      }
    }
    selectMode = true;
    selectedIds = new SvelteSet(filteredProjects.map(p => extractIdFromRelation(p.id || '')));
  }

  // A selected row the filter now hides is deselected, and we say so
  let deselectedNotice = $state('');
  $effect(() => {
    if (bulkDialogOpen || selectedIds.size === 0) return;
    const visible = new Set(filteredProjects.map(p => extractIdFromRelation(p.id || '')));
    const hidden = [...selectedIds].filter(id => !visible.has(id));
    if (hidden.length === 0) return;
    selectedIds = new SvelteSet([...selectedIds].filter(id => visible.has(id)));
    if (selectedIds.size === 0) selectMode = false;
    deselectedNotice = `${hidden.length} selected project${hidden.length === 1 ? '' : 's'} no longer match the filter and ${hidden.length === 1 ? 'was' : 'were'} deselected.`;
  });

  // Scroll container ref for infinite scroll
  let scrollContainer: HTMLDivElement | null = $state(null);

  // Pagination state - synced from store via $effect
  let projects: Project[] = $state([]);
  let isLoading = $state(false);
  let hasMore = $state(true);
  let totalRecords = $state(0);
  let initialized = $state(false);
  // Distinguishes "genuinely zero projects" from "the load failed" - without
  // this, a failed loadInitialPage() (e.g. DB not yet connected) left
  // projects=[] with no visible error (mirrors the Dashboard statsError fix).
  let loadError = $state('');

  // Fees are loaded once, only when a Lead/Submitted card is on screen, to compute
  // the display-only projected margin. A load failure leaves margins as "cost unknown".
  let fees: Fee[] = $state([]);
  let feesRequested = false;
  $effect(() => {
    if (feesRequested) return;
    if (viewMode !== 'board' && !projects.some(p => MARGIN_STATUSES.includes(p.status))) return;
    feesRequested = true;
    getFees()
      .then(result => {
        fees = Array.isArray(result) ? result : [];
      })
      .catch(() => {});
  });

  // Effect to sync paginated store state to local runes
  $effect(() => {
    const unsubscribe = paginatedProjectsStore.store.subscribe(
      (state: PaginatedStoreState<Project>) => {
        projects = state.items;
        isLoading = state.pagination.isLoading;
        hasMore = state.pagination.hasMore;
        totalRecords = state.pagination.totalRecords;
        initialized = state.initialized;
        loadError = state.error || '';
      }
    );
    return unsubscribe;
  });

  function retryLoadProjects() {
    paginatedProjectsStore.actions.reset().catch(() => {});
  }

  // Scroll handler for infinite scroll
  function handleScroll() {
    if (!scrollContainer || isLoading || !hasMore) return;

    const { scrollTop, scrollHeight, clientHeight } = scrollContainer;
    const scrollPercentage = (scrollTop + clientHeight) / scrollHeight;

    // Load more when scrolled past 80%
    if (scrollPercentage >= 0.8) {
      paginatedProjectsStore.actions.loadNextPage();
    }
  }

  // Set up scroll listener when container is available
  $effect(() => {
    if (scrollContainer) {
      scrollContainer.addEventListener('scroll', handleScroll);
      return () => scrollContainer?.removeEventListener('scroll', handleScroll);
    }
  });

  // Filter configuration for projects - uses unified search module
  const filterConfig = (() => {
    const baseConfig = createProjectFilterConfig();
    return {
      ...baseConfig,
      filterFields: {
        status: (project: Project) => project.status,
        country: (project: Project) => project.country,
        city: (project: Project) => project.city
      },
      dateFieldExtractor: (project: Project) => project.time?.updated_at || '',
      dateFieldFormat: 'iso' as const
    };
  })();

  // Build advanced filters from state
  const advanced: AdvancedFilters = $derived({
    statusSet: statusSelected,
    dateRange: { from: dateFrom, to: dateTo }
  });

  // Reactive filtered projects using optimized filter function
  const filteredProjects = $derived(
    applyProjectListFilters(
      createFilterFunction(projects, searchQuery, filters, filterConfig, advanced),
      {
        statuses: new Set(),
        client: clientFilter,
        year: yearFilter,
        text: '',
        idleDays,
        sort: sortMode
      },
      new Date(),
      ref => companyLookup.getCompanyName(ref)
    )
  );
  const uniqueClients = $derived(
    [
      ...new Set(projects.map(p => companyLookup.getCompanyName(p.client_company)).filter(Boolean))
    ].sort()
  );
  const uniqueYears = $derived(
    [
      ...new Set(
        projects.map(p => (p.number?.year ? String(2000 + p.number.year) : '')).filter(Boolean)
      )
    ]
      .sort()
      .reverse()
  );

  function handleNewProject() {
    selectedProject = null;
    showNewProjectModal = true;
  }

  function handleNewProjectClosed() {
    showNewProjectModal = false;
  }

  function handleEditProject(project: Project) {
    selectedProject = project;
    projectModalMode = 'edit';
    showProjectModal = true;
  }

  function handleViewProject(project: Project) {
    selectedProject = project;
    isProjectDetailOpen = true;
  }

  function handleCloseDetail() {
    isProjectDetailOpen = false;
    selectedProject = null;
  }

  function handleEditFromDetail(project: Project | null) {
    // Close detail panel and open edit modal
    isProjectDetailOpen = false;
    selectedProject = project;
    projectModalMode = 'edit';
    showProjectModal = true;
  }

  function clearFilters() {
    searchQuery = clearAllFilters(filters);
    statusSelected = new SvelteSet();
    dateFrom = '';
    dateTo = '';
    clientFilter = '';
    yearFilter = '';
    idleDays = 0;
  }

  // Load projects and settings on mount
  onMount(() => {
    // Load first page of projects using pagination
    // Check store state directly to avoid race condition with $effect subscription
    const storeState = paginatedProjectsStore.actions.getState();
    if (!storeState.initialized) {
      // loadInitialPage() re-throws on failure after capturing state.error
      // (which loadError above surfaces) - swallow here so a load failure
      // doesn't become an unhandled promise rejection.
      paginatedProjectsStore.actions.loadInitialPage().catch(() => {});
    }
    settingsActions.load();
  });

  const statusCounts = $derived(
    projects.reduce<Record<string, number>>((acc, p) => {
      acc[p.status] = (acc[p.status] ?? 0) + 1;
      return acc;
    }, {})
  );

  // Check if any filters are active
  const hasFiltersActive = $derived(
    hasActiveFilters(filters, searchQuery, advanced) ||
      !!clientFilter ||
      !!yearFilter ||
      idleDays > 0
  );

  // Get unique values for dropdown filters
  const uniqueCountries = $derived(getUniqueFieldValues(projects, project => project.country));
  const uniqueCities = $derived(getUniqueFieldValues(projects, project => project.city));

  // Function to get full project folder path
  function getFullProjectPath(project: Project): string {
    const basePath = $settingsStore.project_folder_path;
    if (!basePath) return project.folder || '';

    // Normalize paths - remove trailing slashes from base and leading slashes from folder
    const isWindows = basePath.includes('\\');
    const separator = isWindows ? '\\' : '/';

    // Normalize base path (remove trailing separators)
    let normalizedBase = basePath;
    while (
      normalizedBase.endsWith(separator) ||
      normalizedBase.endsWith('/') ||
      normalizedBase.endsWith('\\')
    ) {
      normalizedBase = normalizedBase.slice(0, -1);
    }

    // Normalize project folder (remove leading separators)
    let normalizedFolder = project.folder || '';
    while (normalizedFolder.startsWith('/') || normalizedFolder.startsWith('\\')) {
      normalizedFolder = normalizedFolder.slice(1);
    }

    if (!normalizedFolder) return normalizedBase;

    // Get the status-based subfolder (e.g., "01 RFPs", "11 Current")
    const statusFolder = getFolderForStatus(project.status || 'rfp');

    return `${normalizedBase}${separator}${statusFolder}${separator}${normalizedFolder}`;
  }

  // Function to open project folder in explorer
  async function openProjectFolder(project: Project) {
    const projectFolderPath = $settingsStore.project_folder_path;
    if (!projectFolderPath) {
      folderError = 'Project folder path not configured. Please set it in Settings.';
      setTimeout(() => (folderError = ''), 5000);
      return;
    }

    const fullPath = getFullProjectPath(project);

    try {
      const result = await openFolderInExplorer(fullPath);
      if (result.includes('Failed')) {
        folderError = 'Failed to open project folder. Please check the path exists.';
        setTimeout(() => (folderError = ''), 5000);
      }
    } catch (error) {
      logApiError('open project folder', error as Error);
      folderError = 'Failed to open project folder. Please check the path exists.';
      setTimeout(() => (folderError = ''), 5000);
    }
  }
</script>

<div class="p-8">
  <!-- Search, Counter, and Add Button Row -->
  <div class="flex justify-between items-center mb-6 gap-4">
    <div class="flex items-center gap-2 flex-1">
      <div class="relative flex-1 max-w-md">
        <input
          type="text"
          placeholder="Search projects..."
          bind:value={searchQuery}
          class="emittiv-search-input"
        />
      </div>
      {#if searchQuery}
        <button
          class="emittiv-icon-btn"
          onclick={() => (searchQuery = '')}
          aria-label="Clear search"
        >
          <svg class="w-4 h-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
            <path
              stroke-linecap="round"
              stroke-linejoin="round"
              stroke-width="2"
              d="M6 18L18 6M6 6l12 12"
            />
          </svg>
        </button>
      {/if}
      <ResultsCounter
        totalItems={totalRecords}
        filteredItems={filteredProjects.length}
        hasFilters={hasFiltersActive}
        entityName="projects"
        loadedItems={projects.length}
        {hasMore}
        inline={true}
        onclearfilters={clearFilters}
      />
    </div>
    <div class="flex flex-shrink-0" role="group" aria-label="View mode">
      <button
        class="emittiv-btn emittiv-btn--sm {viewMode === 'list'
          ? 'emittiv-btn--primary'
          : 'emittiv-btn--secondary'}"
        aria-pressed={viewMode === 'list'}
        onclick={() => (viewMode = 'list')}>List</button
      >
      <button
        class="emittiv-btn emittiv-btn--sm {viewMode === 'board'
          ? 'emittiv-btn--primary'
          : 'emittiv-btn--secondary'}"
        aria-pressed={viewMode === 'board'}
        onclick={() => (viewMode = 'board')}>Board</button
      >
    </div>
    <button
      class="emittiv-btn emittiv-btn--sm {selectMode
        ? 'emittiv-btn--primary'
        : 'emittiv-btn--secondary'} flex-shrink-0"
      onclick={() => {
        selectMode = !selectMode;
        if (!selectMode) clearSelection();
      }}
      aria-label="Toggle selection mode"
      title="Multi-select"
    >
      <svg class="w-4 h-4" fill="none" stroke="currentColor" viewBox="0 0 24 24">
        <path
          stroke-linecap="round"
          stroke-linejoin="round"
          stroke-width="2"
          d="M9 5H7a2 2 0 00-2 2v12a2 2 0 002 2h10a2 2 0 002-2V7a2 2 0 00-2-2h-2M9 5a2 2 0 002 2h2a2 2 0 002-2M9 5a2 2 0 012-2h2a2 2 0 012 2m-6 9l2 2 4-4"
        />
      </svg>
    </button>
    <button
      class="emittiv-fab flex-shrink-0"
      onclick={handleNewProject}
      aria-label="Add new project"
    >
      <svg class="w-5 h-5" fill="none" stroke="currentColor" viewBox="0 0 24 24">
        <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 4v16m8-8H4" />
      </svg>
    </button>
  </div>

  <!-- Filter Options -->
  <div class="flex flex-wrap items-center gap-2 mb-4">
    <!-- Country Filter -->
    <select bind:value={filters.country} class="emittiv-filter-select">
      <option value="">All Countries</option>
      {#each uniqueCountries as country}
        <option value={country}>{country}</option>
      {/each}
    </select>

    <!-- City Filter -->
    <select bind:value={filters.city} class="emittiv-filter-select">
      <option value="">All Cities</option>
      {#each uniqueCities as city}
        <option value={city}>{city}</option>
      {/each}
    </select>

    <select bind:value={clientFilter} class="emittiv-filter-select" aria-label="Client">
      <option value="">All Clients</option>
      {#each uniqueClients as client}
        <option value={client}>{client}</option>
      {/each}
    </select>

    <select bind:value={yearFilter} class="emittiv-filter-select" aria-label="Year">
      <option value="">All Years</option>
      {#each uniqueYears as year}
        <option value={year}>{year}</option>
      {/each}
    </select>

    <select bind:value={idleDays} class="emittiv-filter-select" aria-label="Inactivity">
      <option value={0}>Any activity</option>
      <option value={30}>No activity for more than 30 days</option>
      <option value={90}>No activity for more than 90 days</option>
      <option value={180}>No activity for more than 180 days</option>
    </select>

    <select bind:value={sortMode} class="emittiv-filter-select" aria-label="Sort">
      <option value="">Default order</option>
      <option value="activity-asc">Last activity: oldest first</option>
      <option value="activity-desc">Last activity: newest first</option>
    </select>

    <DateRangeFilter bind:from={dateFrom} bind:to={dateTo} />
  </div>

  <!-- Status Chips -->
  <div class="mb-4">
    <StatusChips
      statuses={PROJECT_STATUSES}
      counts={statusCounts}
      bind:selected={statusSelected}
      activePreset={ACTIVE_PROJECT_STATUSES}
    />
  </div>

  {#if loadError}
    <div class="emittiv-alert emittiv-alert--error" style="margin-bottom: 12px;">
      {loadError}
      <button
        type="button"
        class="emittiv-link"
        onclick={retryLoadProjects}
        style="margin-left: 8px;"
      >
        Retry
      </button>
    </div>
  {:else if isLoading && projects.length === 0}
    <!-- Initial loading state -->
    <div class="flex flex-col items-center justify-center py-12">
      <div class="emittiv-spinner emittiv-spinner--page"></div>
      <p class="text-emittiv-light text-sm">Loading projects...</p>
    </div>
  {:else if projects.length === 0}
    <EmptyState
      icon="M19 11H5m14 0a2 2 0 012 2v6a2 2 0 01-2 2H5a2 2 0 01-2-2v-6a2 2 0 012-2m14 0V9a2 2 0 00-2-2M5 11V9a2 2 0 012-2m0 0V5a2 2 0 012-2h6a2 2 0 012 2v2M7 7h10"
      title="No Projects Yet"
      description="Create your first project to get started with managing your proposals and tracking progress."
      actionText="Create Project"
      onAction={handleNewProject}
    />
  {:else if filteredProjects.length === 0}
    <div class="text-center py-12">
      <svg
        class="w-16 h-16 mx-auto mb-4 text-emittiv-light opacity-40"
        fill="none"
        stroke="currentColor"
        viewBox="0 0 24 24"
      >
        <path
          stroke-linecap="round"
          stroke-linejoin="round"
          stroke-width="2"
          d="M21 21l-6-6m2-5a7 7 0 11-14 0 7 7 0 0114 0z"
        />
      </svg>
      <h3 class="text-lg font-medium text-emittiv-light mb-2">No projects found</h3>
      <p class="text-emittiv-light opacity-60 mb-4">Try adjusting your search or filters</p>
      <button onclick={clearFilters} class="emittiv-link text-sm"> Clear all filters </button>
    </div>
  {:else}
    {#if folderError}
      <div class="emittiv-alert emittiv-alert--error" style="margin: 8px 0;">{folderError}</div>
    {/if}
    {#if bulkActionError}
      <div class="emittiv-alert emittiv-alert--error" style="margin: 8px 0;">{bulkActionError}</div>
    {/if}

    {#if deselectedNotice}
      <div class="emittiv-alert" role="status" style="margin: 8px 0;">
        {deselectedNotice}
        <button type="button" class="emittiv-link" onclick={() => (deselectedNotice = '')}>
          Dismiss
        </button>
      </div>
    {/if}
    <div class="flex items-center gap-3 mb-2 text-sm">
      <button type="button" class="emittiv-link" disabled={loadingAll} onclick={selectAllFiltered}>
        {#if loadingAll}
          Loading all projects...
        {:else if hasMore}
          Load all {totalRecords} projects, then select all in this filter
        {:else}
          Select all {filteredProjects.length} in this filter
        {/if}
      </button>
      {#if hasMore}
        <span class="text-emittiv-light">
          {projects.length} of {totalRecords} projects loaded, so the filter only sees those.
        </span>
      {/if}
    </div>

    <!-- Bulk Action Bar -->
    <BulkActionBar
      selectedCount={selectedIds.size}
      entityType="projects"
      statuses={[...PROJECT_STATUSES]}
      ondelete={handleBulkDelete}
      onstatuschange={handleBulkStatusChange}
      onclear={clearSelection}
    />

    {#if viewMode === 'board'}
      <ProjectBoard
        projects={filteredProjects}
        {fees}
        getCompanyName={ref => companyLookup.getCompanyName(ref)}
        onview={project => handleViewProject(project)}
      />
    {:else}
      <!-- Scrollable container for infinite scroll -->
      <div bind:this={scrollContainer} class="grid gap-3 max-h-scroll overflow-y-auto pr-2 pt-1">
        {#each filteredProjects as project}
          <ProjectCard
            {project}
            selectable={selectMode}
            selected={selectedIds.has(extractIdFromRelation(project.id || ''))}
            margin={projectedMargin(project.status, project.id, fees)}
            onFolderClick={openProjectFolder}
            onedit={project => handleEditProject(project)}
            onview={project => handleViewProject(project)}
            onselect={() => toggleSelect(extractIdFromRelation(project.id || ''))}
            onstatusclick={status => {
              const next = new SvelteSet(statusSelected);
              if (next.has(status)) next.delete(status);
              else next.add(status);
              statusSelected = next;
            }}
          />
        {/each}

        <!-- Footer indicator -->
        {#if projects.length > 0}
          <div class="text-center py-4 text-emittiv-light text-xs opacity-60">
            {#if isLoading && projects.length > 0}
              <div class="flex items-center justify-center gap-2">
                <div class="emittiv-spinner"></div>
                <span>Loading more...</span>
              </div>
            {:else if hasMore}
              <span>Showing {projects.length} of {totalRecords} projects</span>
            {:else}
              <span>{totalRecords} projects</span>
            {/if}
          </div>
        {/if}
      </div>
    {/if}
  {/if}
</div>

<BulkStatusDialog
  bind:isOpen={bulkDialogOpen}
  projects={bulkProjects}
  newStatus={bulkTargetStatus}
  fees={$feesStore}
  deps={bulkDeps}
  onclose={handleBulkDialogClosed}
/>

<!-- New Project Modal -->
<NewProjectModal bind:isOpen={showNewProjectModal} onclose={handleNewProjectClosed} />

<!-- Edit Project Modal -->
<ProjectModal
  bind:isOpen={showProjectModal}
  project={selectedProject}
  mode={projectModalMode}
  onclose={() => (showProjectModal = false)}
/>

<!-- Project Detail Panel -->
<ProjectDetail
  isOpen={isProjectDetailOpen}
  project={selectedProject}
  onclose={handleCloseDetail}
  onedit={handleEditFromDetail}
/>
