<script lang="ts">
  import { tick, untrack } from 'svelte';
  import type { Fee } from '../../../types';
  import type {
    PricingBreakdown,
    PricingConfig,
    Discipline,
    Stage,
    PricingCell,
    PostContractItem,
    ReimbursableCost,
    PaymentSchedule
  } from '../../../types/database';
  import { extractSurrealId } from '$lib/utils/surrealdb';
  import {
    createDefaultDisciplines,
    createDefaultDesignStages,
    createDefaultPostContractStages,
    calculatePricingTotals,
    DEFAULT_PRICING_CONFIG
  } from '../../../types/database';
  import { updateFeePricing, unlockFeeStage, type PricingUpdate } from '$lib/api/fees';
  import { isStageLocked } from './stageLock';
  import { logApiError } from '$lib/services/logger';
  import { feeLogger } from '$lib/services/activityLogger';
  import {
    buildPreset,
    applyPreset,
    presetResetSummary,
    loadPresets,
    savePreset,
    type FeePreset
  } from '$lib/utils/feePreset';
  import BaseModal from '../BaseModal.svelte';
  import Button from '../Button.svelte';
  import PricingCalculatorPanel from './PricingCalculatorPanel.svelte';
  import DisciplinesPanel from './DisciplinesPanel.svelte';
  import StagesPanel from './StagesPanel.svelte';
  import CostsPanel from './CostsPanel.svelte';
  import PaymentSchedulePanel from './PaymentSchedulePanel.svelte';
  import PricingSummaryBar from './PricingSummaryBar.svelte';

  let {
    isOpen = $bindable(false),
    fee = null as Fee | null,
    onsave,
    onclose
  }: {
    isOpen?: boolean;
    fee?: Fee | null;
    onsave?: () => void;
    onclose?: () => void;
  } = $props();

  // UI state
  let activeTab: 'disciplines' | 'stages' | 'costs' | 'calculator' | 'payments' =
    $state('disciplines');
  let saving = $state(false);
  let error = $state('');
  let message = $state('');

  // Pricing state - initialized from fee or defaults
  // IMPORTANT: Initialize with empty defaults to prevent undefined errors
  // before initializePricingData() runs
  let config: PricingConfig | null = $state(null);
  let disciplines: Discipline[] = $state([]);
  let stages: Stage[] = $state([]);
  let cells: PricingCell[] = $state([]);
  let postContractItems: PostContractItem[] = $state([]);
  let reimbursableCosts: ReimbursableCost[] = $state([]);
  let paymentSchedule: PaymentSchedule = $state({
    entries: [],
    total_invoiced: 0,
    total_paid: 0,
    total_outstanding: 0
  });

  // Stage lock: issued/accepted fees are read-only until unlocked explicitly.
  let unlockedHere = $state(false);
  let unlockReason = $state('');
  let unlocking = $state(false);
  const locked = $derived(fee ? !unlockedHere && isStageLocked(fee) : false);

  async function handleUnlock() {
    if (!fee?.id) return;
    const reason = unlockReason.trim();
    if (!reason) {
      error = 'Enter a reason to unlock the stages';
      return;
    }
    unlocking = true;
    error = '';
    try {
      const feeId = extractSurrealId(fee.id);
      if (!feeId) {
        error = 'Cannot unlock: Invalid fee ID format';
        return;
      }
      await unlockFeeStage(feeId, reason);
      unlockedHere = true;
      unlockReason = '';
      message = 'Stages unlocked (logged to the activity log)';
    } catch (err) {
      logApiError('unlock fee stage', err as Error);
      error = `Failed to unlock: ${err}`;
    } finally {
      unlocking = false;
    }
  }

  // Initialize pricing data when modal opens
  $effect(() => {
    if (isOpen && fee) {
      // Track only isOpen/fee. Initialisation writes (and reads) all pricing state,
      // which would otherwise re-trigger this effect in a loop.
      untrack(() => {
        unlockedHere = false;
        unlockReason = '';
        initializePricingData();
      });
    }
  });

  function initializePricingData() {
    if (fee?.pricing) {
      // Load existing pricing data
      config = { ...fee.pricing.config };
      disciplines = [...fee.pricing.disciplines];
      stages = [...fee.pricing.stages];
      cells = [...fee.pricing.cells];
      reimbursableCosts = fee.pricing.costs ? [...fee.pricing.costs] : [];
    } else {
      // Initialize with defaults
      const defaultDisciplines = createDefaultDisciplines();
      const defaultDesignStages = createDefaultDesignStages();
      const defaultPostContractStages = createDefaultPostContractStages();

      config = {
        ...DEFAULT_PRICING_CONFIG,
        target_fee: 0,
        quoted_fee: 0
      };
      disciplines = defaultDisciplines;
      stages = [...defaultDesignStages, ...defaultPostContractStages];
      cells = [];
      reimbursableCosts = [];
    }

    // Post-contract items
    postContractItems = fee?.post_contract_items ? [...fee.post_contract_items] : [];

    // Payment schedule
    paymentSchedule = fee?.payment_schedule
      ? { ...fee.payment_schedule }
      : {
          entries: [],
          total_invoiced: 0,
          total_paid: 0,
          total_outstanding: 0
        };

    // Clear any previous messages
    error = '';
    message = '';

    // Baseline for the unsaved-changes guard, taken once children have mounted
    // so any normalisation they do on mount is not counted as an edit. Until
    // then the guard is off (empty baseline).
    baseline = '';
    showDiscardConfirm = false;
    tick().then(() => {
      baseline = untrack(snapshotState);
    });
  }

  function snapshotState(): string {
    return JSON.stringify({
      config,
      disciplines,
      stages,
      cells,
      postContractItems,
      reimbursableCosts,
      paymentSchedule
    });
  }

  let baseline = $state('');
  let showDiscardConfirm = $state(false);
  const isDirty = $derived(baseline !== '' && snapshotState() !== baseline);

  // Calculate totals reactively
  const totals = $derived(
    calculatePricingTotals(
      cells,
      postContractItems,
      reimbursableCosts,
      config ?? DEFAULT_PRICING_CONFIG,
      stages
    )
  );

  // Build pricing breakdown for summary bar
  const pricingBreakdown = $derived(
    config
      ? ({
          config,
          disciplines,
          stages,
          cells,
          costs: reimbursableCosts,
          ...totals
        } as PricingBreakdown)
      : null
  );

  // Build pricing breakdown for saving
  function buildPricingBreakdown(): PricingBreakdown {
    if (!config) {
      throw new Error('Cannot build pricing breakdown: config is not initialized');
    }
    return {
      config,
      disciplines,
      stages,
      cells,
      costs: reimbursableCosts,
      ...totals
    };
  }

  // Update handlers for child components
  function handleConfigUpdate(newConfig: PricingConfig) {
    config = newConfig;
  }

  function handleCellsUpdate(newCells: PricingCell[]) {
    cells = newCells;
  }

  // Fee presets (stages, percentages, disciplines; no amounts or company)
  let presets: FeePreset[] = $state(loadPresets());
  let presetName = $state('');
  let selectedPreset = $state('');

  function handleSavePreset() {
    if (!presetName.trim()) return;
    presets = savePreset(buildPreset(presetName, stages, disciplines));
    selectedPreset = presetName.trim();
    presetName = '';
  }

  // Applying a preset gives every stage and discipline a new id, so everything
  // keyed to the old ids is reset. When that would discard entered data
  // (overrides, costs, payment milestones, priced post-contract items) the
  // user must confirm first; presets are meant for fresh fees.
  let pendingPresetReset: string[] | null = $state(null);

  function handleApplyPreset() {
    if (locked) {
      error = 'Stages are locked: unlock them to apply a preset';
      return;
    }
    const preset = presets.find(p => p.name === selectedPreset);
    if (!preset) return;
    const lost = presetResetSummary({
      cells,
      reimbursableCosts,
      paymentSchedule,
      postContractItems
    });
    if (lost.length > 0) {
      pendingPresetReset = lost;
      return;
    }
    applyPresetNow(preset);
  }

  function confirmApplyPreset() {
    const preset = presets.find(p => p.name === selectedPreset);
    pendingPresetReset = null;
    if (preset && !locked) applyPresetNow(preset);
  }

  function applyPresetNow(preset: FeePreset) {
    const applied = applyPreset(preset);
    stages = applied.stages;
    disciplines = applied.disciplines;
    // Dependent data pointed at the old ids: reset it so nothing is orphaned.
    // Cells and post-contract items regenerate from the new stages.
    cells = [];
    reimbursableCosts = [];
    postContractItems = [];
    paymentSchedule = { entries: [], total_invoiced: 0, total_paid: 0, total_outstanding: 0 };
  }

  function handleDisciplinesUpdate(newDisciplines: Discipline[]) {
    disciplines = newDisciplines;
  }

  function handleStagesUpdate(newStages: Stage[]) {
    stages = newStages;
  }

  function handlePostContractUpdate(newItems: PostContractItem[]) {
    postContractItems = newItems;
  }

  function handleCostsUpdate(newCosts: ReimbursableCost[]) {
    reimbursableCosts = newCosts;
  }

  function handlePaymentScheduleUpdate(newSchedule: PaymentSchedule) {
    paymentSchedule = newSchedule;
  }

  // Save pricing data
  async function handleSave() {
    if (!fee?.id) {
      error = 'Cannot save: No fee ID';
      return;
    }

    saving = true;
    error = '';
    message = '';

    try {
      // Extract the ID (handles both string and SurrealThing types)
      const feeId = extractSurrealId(fee.id);
      if (!feeId) {
        error = 'Cannot save: Invalid fee ID format';
        return;
      }

      // A locked fee only takes payment status changes (invoiced/paid, dates,
      // references): send the schedule alone. The backend refuses anything
      // else and writes the activity log entry itself.
      const pricingUpdate: PricingUpdate = locked
        ? { payment_schedule: paymentSchedule }
        : {
            pricing: buildPricingBreakdown(),
            post_contract_items: postContractItems,
            reimbursable_costs: reimbursableCosts,
            payment_schedule: paymentSchedule
          };

      const updatedFee = await updateFeePricing(feeId, pricingUpdate);

      // This modal calls updateFeePricing() directly instead of going
      // through feesActions.update() (a separate, pricing-specific Tauri
      // command), so it never picked up feesActions' activity logging -
      // added explicitly here (obs: dispatched 2026-09-27 activity-feed
      // task; pricing edits are one of the most frequent fee writes and
      // were entirely unlogged).
      if (!locked) {
        feeLogger.onUpdate(updatedFee, [
          'pricing',
          'post_contract_items',
          'reimbursable_costs',
          'payment_schedule'
        ]);
      }

      message = 'Pricing saved successfully';
      baseline = snapshotState();

      // Close modal after a brief delay to show success message
      setTimeout(() => {
        onsave?.();
        closeModal();
      }, 1000);
    } catch (err) {
      logApiError('save pricing', err as Error);
      error = `Failed to save pricing: ${err}`;
    } finally {
      saving = false;
    }
  }

  function closeModal() {
    showDiscardConfirm = false;
    isOpen = false;
    onclose?.();
  }

  // Panels mount lazily and may recompute derived values (e.g. the calculator's
  // quoted fee and cells) on first mount. If nothing was edited before the switch,
  // re-baseline once the new panel has settled so that is not counted as an edit.
  function switchTab(id: typeof activeTab) {
    const wasClean = baseline !== '' && !isDirty;
    activeTab = id;
    if (wasClean) {
      tick()
        .then(() => tick())
        .then(() => {
          baseline = untrack(snapshotState);
        });
    }
  }

  // Cancel, Escape, the close button and the backdrop all land here
  function requestClose() {
    if (isDirty && !saving) {
      showDiscardConfirm = true;
      return;
    }
    closeModal();
  }

  // Tab configuration - Order: Disciplines → Stages → Costs → Calculator → Payments
  const tabs = [
    {
      id: 'disciplines',
      label: 'Disciplines',
      icon: 'M19 11H5m14 0a2 2 0 012 2v6a2 2 0 01-2 2H5a2 2 0 01-2-2v-6a2 2 0 012-2m14 0V9a2 2 0 00-2-2M5 11V9a2 2 0 012-2m0 0V5a2 2 0 012-2h6a2 2 0 012 2v2M7 7h10'
    },
    {
      id: 'stages',
      label: 'Stages',
      icon: 'M9 5H7a2 2 0 00-2 2v12a2 2 0 002 2h10a2 2 0 002-2V7a2 2 0 00-2-2h-2M9 5a2 2 0 002 2h2a2 2 0 002-2M9 5a2 2 0 012-2h2a2 2 0 012 2m-3 7h3m-3 4h3m-6-4h.01M9 16h.01'
    },
    {
      id: 'costs',
      label: 'Costs',
      icon: 'M12 8c-1.657 0-3 .895-3 2s1.343 2 3 2 3 .895 3 2-1.343 2-3 2m0-8c1.11 0 2.08.402 2.599 1M12 8V7m0 1v8m0 0v1m0-1c-1.11 0-2.08-.402-2.599-1M21 12a9 9 0 11-18 0 9 9 0 0118 0z'
    },
    {
      id: 'calculator',
      label: 'Calculator',
      icon: 'M9 7h6m0 10v-3m-3 3h.01M9 17h.01M9 14h.01M12 14h.01M15 11h.01M12 11h.01M9 11h.01M7 21h10a2 2 0 002-2V5a2 2 0 00-2-2H7a2 2 0 00-2 2v14a2 2 0 002 2z'
    },
    {
      id: 'payments',
      label: 'Payments',
      icon: 'M17 9V7a2 2 0 00-2-2H5a2 2 0 00-2 2v6a2 2 0 002 2h2m2 4h10a2 2 0 002-2v-6a2 2 0 00-2-2H9a2 2 0 00-2 2v6a2 2 0 002 2zm7-5a2 2 0 11-4 0 2 2 0 014 0z'
    }
  ] as const;
</script>

<BaseModal
  {isOpen}
  title="Fee Pricing: {fee?.number || 'Unknown'}"
  maxWidth="1100px"
  onclose={requestClose}
>
  <div class="flex flex-col h-full">
    <!-- Summary Bar (always visible) -->
    {#if config}
      <div class="mb-2">
        <PricingSummaryBar pricing={pricingBreakdown} />
      </div>
    {/if}

    <!-- Tab Navigation -->
    <div class="flex gap-0.5 mb-2 border-b border-emittiv-dark pb-1">
      {#each tabs as tab}
        <button
          type="button"
          class="emittiv-tab"
          class:emittiv-tab--active={activeTab === tab.id}
          onclick={() => switchTab(tab.id)}
        >
          <svg class="emittiv-tab__icon" fill="none" stroke="currentColor" viewBox="0 0 24 24">
            <path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d={tab.icon} />
          </svg>
          {tab.label}
        </button>
      {/each}
    </div>

    {#if locked}
      <div class="emittiv-alert emittiv-alert--warning mb-2" data-testid="stage-lock-banner">
        <p class="emittiv-alert__title">Stages are locked</p>
        <p class="emittiv-alert__subtitle">
          This fee has been issued or accepted. Create a new revision to change pricing, or unlock
          it explicitly (the unlock is logged). Payment status (invoiced, paid) can still be
          recorded on the Payments tab.
        </p>
        <div class="flex gap-2 items-center">
          <input
            type="text"
            class="emittiv-input"
            aria-label="Unlock reason"
            placeholder="Reason for unlocking"
            bind:value={unlockReason}
          />
          <button
            type="button"
            onclick={handleUnlock}
            disabled={unlocking}
            class="emittiv-confirm-btn emittiv-confirm-btn--outline emittiv-confirm-btn--outline-orange"
          >
            Unlock stages
          </button>
        </div>
      </div>
    {/if}

    <!-- Tab Content (a disabled fieldset makes every panel input read-only while locked) -->
    <fieldset
      disabled={locked && activeTab !== 'payments'}
      class="flex-1 overflow-y-auto pr-1 min-w-0 border-0 p-0 m-0"
    >
      {#if activeTab === 'stages' || activeTab === 'disciplines'}
        <div class="mb-3 flex flex-wrap items-center gap-2" data-testid="fee-presets">
          <select bind:value={selectedPreset} aria-label="Fee preset">
            <option value="">Select preset…</option>
            {#each presets as preset (preset.name)}
              <option value={preset.name}>{preset.name}</option>
            {/each}
          </select>
          <Button variant="secondary" on:click={handleApplyPreset} disabled={!selectedPreset}>
            Apply preset
          </Button>
          <input type="text" placeholder="New preset name" bind:value={presetName} />
          <Button variant="secondary" on:click={handleSavePreset} disabled={!presetName.trim()}>
            Save as preset
          </Button>
        </div>
      {/if}
      {#if activeTab === 'calculator' && config}
        <PricingCalculatorPanel
          bind:config
          {disciplines}
          {stages}
          bind:cells
          bind:postContractItems
          onUpdateConfig={handleConfigUpdate}
          onUpdateCells={handleCellsUpdate}
          onUpdatePostContract={handlePostContractUpdate}
        />
      {:else if activeTab === 'disciplines'}
        <DisciplinesPanel bind:disciplines onUpdate={handleDisciplinesUpdate} />
      {:else if activeTab === 'stages'}
        <StagesPanel bind:stages onUpdateStages={handleStagesUpdate} />
      {:else if activeTab === 'costs'}
        <CostsPanel bind:costs={reimbursableCosts} {stages} onUpdate={handleCostsUpdate} />
      {:else if activeTab === 'payments' && config}
        <PaymentSchedulePanel
          bind:schedule={paymentSchedule}
          {stages}
          {cells}
          {config}
          designTotal={totals.design_phase_total}
          onUpdate={handlePaymentScheduleUpdate}
          statusOnly={locked}
        />
      {/if}
    </fieldset>

    <!-- Error/Success Messages -->
    {#if error}
      <div class="emittiv-alert emittiv-alert--sm emittiv-alert--error mt-2">
        {error}
      </div>
    {/if}

    {#if message}
      <div class="emittiv-alert emittiv-alert--sm emittiv-alert--success mt-2">
        {message}
      </div>
    {/if}

    {#if pendingPresetReset}
      <div class="emittiv-alert emittiv-alert--warning mt-2" data-testid="preset-reset-confirm">
        <p class="emittiv-alert__title">Apply preset and reset this fee's pricing data?</p>
        <p class="emittiv-alert__subtitle">
          The preset replaces all stages and disciplines, so this will remove
          {pendingPresetReset.join(', ')}. Nothing is saved until you press Save.
        </p>
        <div class="flex gap-2">
          <button
            type="button"
            onclick={confirmApplyPreset}
            class="emittiv-confirm-btn emittiv-confirm-btn--primary"
          >
            Apply and reset
          </button>
          <button
            type="button"
            onclick={() => (pendingPresetReset = null)}
            class="emittiv-confirm-btn emittiv-confirm-btn--outline emittiv-confirm-btn--outline-orange"
          >
            Keep current pricing
          </button>
        </div>
      </div>
    {/if}

    {#if showDiscardConfirm}
      <div class="emittiv-alert emittiv-alert--warning mt-2">
        <p class="emittiv-alert__title">Discard unsaved pricing changes?</p>
        <p class="emittiv-alert__subtitle">Your changes have not been saved.</p>
        <div class="flex gap-2">
          <button
            type="button"
            onclick={closeModal}
            class="emittiv-confirm-btn emittiv-confirm-btn--primary"
          >
            Discard
          </button>
          <button
            type="button"
            onclick={() => (showDiscardConfirm = false)}
            class="emittiv-confirm-btn emittiv-confirm-btn--outline emittiv-confirm-btn--outline-orange"
          >
            Keep Editing
          </button>
        </div>
      </div>
    {/if}

    <!-- Actions -->
    <div class="flex justify-end gap-2 mt-3 pt-3 border-t border-emittiv-dark">
      <Button variant="secondary" size="md" on:click={requestClose} disabled={saving}>Cancel</Button
      >
      <Button
        variant="primary"
        size="md"
        on:click={handleSave}
        disabled={saving || (locked && !isDirty)}
      >
        {#if saving}
          <div class="emittiv-spinner-sm"></div>
        {/if}
        Save Pricing
      </Button>
    </div>
  </div>
</BaseModal>
