<script lang="ts">
  import type { Project, Fee } from '../../types';
  import { PROJECT_STATUSES } from '$lib/constants';
  import { projectFeeInfo } from '$lib/utils/margin';
  import { formatCurrency } from '$lib/utils/format';
  import { extractIdFromRelation } from '$lib/utils/surrealdb';

  let {
    projects,
    fees = [],
    getCompanyName = () => '',
    onview
  }: {
    projects: Project[];
    fees?: Fee[];
    getCompanyName?: (companyRef: string) => string;
    onview?: (project: Project) => void;
  } = $props();

  const columns = $derived(
    PROJECT_STATUSES.map(status => ({
      status,
      items: projects.filter(p => p.status === status)
    }))
  );

  function cardInfo(project: Project) {
    const info = projectFeeInfo(project.id, fees);
    const company =
      project.client_company || (info.companyId ? getCompanyName(info.companyId) : '') || '—';
    const fee = info.value === null ? '—' : formatCurrency(info.value, info.currency ?? 'AED');
    return { company, fee };
  }
</script>

<div class="flex gap-3 overflow-x-auto pb-2" data-testid="project-board">
  {#each columns as column (column.status)}
    <section
      class="flex-shrink-0 w-64 flex flex-col gap-2"
      data-testid="board-column"
      data-status={column.status}
      aria-label={column.status}
    >
      <header class="flex justify-between items-center text-sm font-medium text-emittiv-light">
        <span>{column.status}</span>
        <span data-testid="board-column-count">{column.items.length}</span>
      </header>
      {#each column.items as project (project.id ?? project.number?.id ?? project.name)}
        {@const info = cardInfo(project)}
        <button
          type="button"
          class="emittiv-card text-left p-3"
          data-testid="board-card"
          onclick={() => onview?.(project)}
          aria-label={`View project ${project.name}`}
        >
          <div class="emittiv-card-title" data-testid="board-card-number">
            {project.number?.id ?? extractIdFromRelation(project.id || '')}
          </div>
          <div class="text-sm" data-testid="board-card-name">{project.name}</div>
          <div class="text-xs text-emittiv-lighter" data-testid="board-card-company">
            {info.company}
          </div>
          <div class="text-xs" data-testid="board-card-fee">{info.fee}</div>
        </button>
      {/each}
    </section>
  {/each}
</div>
