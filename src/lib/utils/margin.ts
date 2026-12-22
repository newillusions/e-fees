import type { Fee, PricingCell, PricingConfig, Stage } from '../../types/database';
import { extractIdFromRelation } from './surrealdb';

/** Project statuses on which the projected margin is displayed. */
export const MARGIN_STATUSES: readonly string[] = ['Lead', 'Submitted'];

/** Fee statuses that no longer represent a live proposal. */
const DEAD_FEE_STATUSES: readonly string[] = ['Superseded', 'Rejected', 'No Response'];

export type ProjectedMargin =
  | { known: false }
  | { known: true; amount: number; percent: number; config: PricingConfig | undefined };

const UNKNOWN: ProjectedMargin = { known: false };

function isNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

/** Total internal cost, only when EVERY stage carries a cost (a partial sum would overstate margin). */
export function totalInternalCost(stages: Stage[] | undefined): number | null {
  if (!stages || stages.length === 0) return null;
  let total = 0;
  for (const stage of stages) {
    if (!isNumber(stage.internal_cost)) return null;
    total += stage.internal_cost;
  }
  return total;
}

/** Fee value excluding VAT and reimbursables. */
function feeValue(fee: Fee): number | null {
  const pricing = fee.pricing;
  if (!pricing) return null;
  if (!isNumber(pricing.design_phase_total) || !isNumber(pricing.post_contract_total)) return null;
  const value = pricing.design_phase_total + pricing.post_contract_total;
  return value > 0 ? value : null;
}

/** Latest live fee for a project (by issue_date, then revision). */
function currentFee(fees: Fee[], projectId: string): Fee | undefined {
  const key = extractIdFromRelation(projectId);
  return fees
    .filter(f => extractIdFromRelation(f.project_id || '') === key)
    .filter(f => !DEAD_FEE_STATUSES.includes(f.status))
    .sort(
      (a, b) =>
        (b.issue_date || '').localeCompare(a.issue_date || '') || (b.rev ?? 0) - (a.rev ?? 0)
    )[0];
}

/**
 * Projected margin for a pipeline project. Returns { known: false } unless the
 * project is Lead/Submitted AND a live fee has a fee value AND every stage has
 * an internal cost. Never returns 0 or a guess for missing data.
 */
export function projectedMargin(
  status: string | undefined,
  projectId: string | undefined,
  fees: Fee[]
): ProjectedMargin {
  if (!status || !MARGIN_STATUSES.includes(status) || !projectId) return UNKNOWN;
  const fee = currentFee(fees, projectId);
  if (!fee) return UNKNOWN;
  const value = feeValue(fee);
  const cost = totalInternalCost(fee.pricing?.stages);
  if (value === null || cost === null) return UNKNOWN;
  const amount = value - cost;
  return { known: true, amount, percent: (amount / value) * 100, config: fee.pricing?.config };
}

/** Live fee for a project plus its fee value (null when unknown). Display only. */
export function projectFeeInfo(
  projectId: string | undefined,
  fees: Fee[]
): { value: number | null; companyId: string | undefined; currency: string | undefined } {
  if (!projectId) return { value: null, companyId: undefined, currency: undefined };
  const fee = currentFee(fees, projectId);
  if (!fee) return { value: null, companyId: undefined, currency: undefined };
  return {
    value: feeValue(fee),
    companyId: fee.company_id,
    currency: fee.pricing?.config?.currency
  };
}

export interface StageMarginRow {
  stageId: string;
  code: string;
  name: string;
  fee: number;
  cost: number | null;
  marginPercent: number | null;
}

function marginPercentOf(fee: number, cost: number | null): number | null {
  if (cost === null || fee <= 0) return null;
  return ((fee - cost) / fee) * 100;
}

/**
 * Per-stage fee, internal cost and margin % for the pricing summary (display
 * only). Fee = sum of cells (override wins). Blank cost => null, never 0.
 */
export function stageMargins(
  stages: Stage[] | undefined,
  cells: PricingCell[] | undefined
): { rows: StageMarginRow[]; total: Omit<StageMarginRow, 'stageId' | 'code' | 'name'> } {
  const rows = (stages ?? []).map(stage => {
    const fee = (cells ?? [])
      .filter(c => c.stage_id === stage.id)
      .reduce((sum, c) => sum + (c.override_amount ?? c.amount), 0);
    const cost = isNumber(stage.internal_cost) ? stage.internal_cost : null;
    return {
      stageId: stage.id,
      code: stage.code,
      name: stage.name,
      fee,
      cost,
      marginPercent: marginPercentOf(fee, cost)
    };
  });
  const fee = rows.reduce((sum, r) => sum + r.fee, 0);
  const cost = totalInternalCost(stages);
  return { rows, total: { fee, cost, marginPercent: marginPercentOf(fee, cost) } };
}
