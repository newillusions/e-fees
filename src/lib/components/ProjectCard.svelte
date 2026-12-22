<script lang="ts">
  import BaseListCard from './BaseListCard.svelte';
  import ActionButton from './ActionButton.svelte';
  import StatusBadge from './StatusBadge.svelte';
  import type { Project } from '../../types';
  import { MARGIN_STATUSES, type ProjectedMargin } from '$lib/utils/margin';
  import { formatCurrency } from '$lib/utils/format';

  let {
    project,
    clickable = true,
    showFolderLink = true,
    onFolderClick = undefined,
    selectable = false,
    selected = false,
    margin = undefined,
    onedit,
    onview,
    onselect,
    onstatusclick
  }: {
    project: Project;
    clickable?: boolean;
    showFolderLink?: boolean;
    onFolderClick?: ((project: Project) => void) | undefined;
    selectable?: boolean;
    selected?: boolean;
    /** Projected margin (display only). Rendered on Lead/Submitted cards only. */
    margin?: ProjectedMargin;
    onedit?: (project: Project) => void;
    onview?: (project: Project) => void;
    onselect?: (selected: boolean) => void;
    onstatusclick?: (status: string) => void;
  } = $props();

  function handleCardClick() {
    if (clickable) {
      onview?.(project);
    }
  }

  function handleEdit(event: Event) {
    event.stopPropagation();
    onedit?.(project);
  }

  function handleView(event: Event) {
    event.stopPropagation();
    onview?.(project);
  }

  function handleFolderClick(event: Event) {
    event.stopPropagation();
    if (onFolderClick) {
      onFolderClick(project);
    }
  }

  const showMargin = $derived(!!margin && MARGIN_STATUSES.includes(project.status));
</script>

<BaseListCard {clickable} {selectable} {selected} onclick={handleCardClick} {onselect}>
  <!-- Title -->
  <svelte:fragment slot="title">
    <h3 class="emittiv-card-title">
      {project.number?.id} - {project.name}
    </h3>
  </svelte:fragment>

  <!-- Subtitle -->
  <svelte:fragment slot="subtitle">
    <p class="text-sm text-emittiv-lighter">
      {project.area}, {project.city}, {project.country}
    </p>
  </svelte:fragment>

  <!-- Badge -->
  <svelte:fragment slot="badge">
    <StatusBadge status={project.status} type="project" onclick={onstatusclick} />
  </svelte:fragment>

  <!-- Actions -->
  <svelte:fragment slot="actions">
    <ActionButton type="edit" ariaLabel="Edit project" onclick={handleEdit} />
    <ActionButton type="view" ariaLabel="View project details" onclick={handleView} />
  </svelte:fragment>

  <!-- Extra - Full width body section with all metadata -->
  <svelte:fragment slot="extra">
    <div class="emittiv-card-meta">
      {#if showFolderLink && project.folder}
        <button
          on:click={handleFolderClick}
          class="emittiv-link"
          title="Click to open in file explorer"
        >
          {project.folder}
        </button>
      {/if}
      <span>Short Name:<br />{project.name_short || '—'}</span>
      <span
        >Created:<br />{project.time?.created_at
          ? new Date(project.time.created_at).toISOString().slice(2, 10).replace(/-/g, '')
          : '—'}</span
      >
      <span
        >Updated:<br />{project.time?.updated_at
          ? new Date(project.time.updated_at).toISOString().slice(2, 10).replace(/-/g, '')
          : '—'}</span
      >
      {#if showMargin && margin}
        <span data-testid="project-margin"
          >Margin:<br />{#if margin.known}{formatCurrency(
              margin.amount,
              margin.config?.currency ?? 'AED'
            )} ({margin.percent.toFixed(0)}%){:else}cost unknown{/if}</span
        >
      {/if}
    </div>
  </svelte:fragment>
</BaseListCard>
