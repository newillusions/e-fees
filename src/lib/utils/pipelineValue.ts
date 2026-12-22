import type { Fee, FeeStatus } from '../../types/database';

/** Statuses that make up the open pipeline, in display order. */
export const OPEN_PIPELINE_STATUSES: readonly FeeStatus[] = ['Draft', 'Sent', 'Negotiation'];

export interface PipelineStatusValue {
  status: FeeStatus;
  /** Number of open fees with this status (priced or not). */
  count: number;
  /** Fees with no usable pricing total; excluded from `totals`, never counted as 0. */
  unpriced: number;
  /** Sum of grand_total per currency, sorted by currency code. Never mixed across currencies. */
  totals: { currency: string; amount: number }[];
}

export interface PipelineValue {
  byStatus: PipelineStatusValue[];
  /** Open pipeline per currency across all open statuses, sorted by currency code. */
  totals: { currency: string; amount: number }[];
  /** Total open fees (priced or not). */
  count: number;
}

function addTo(map: Map<string, number>, currency: string, amount: number) {
  map.set(currency, (map.get(currency) ?? 0) + amount);
}

function toList(map: Map<string, number>) {
  return [...map.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([currency, amount]) => ({ currency, amount }));
}

/**
 * Open pipeline value (Draft, Sent, Negotiation fees) per status and per
 * currency, using each fee's pricing grand_total in its own pricing currency.
 * Amounts are never summed across currencies. Fees without a finite total or
 * currency are counted in `unpriced` rather than treated as zero.
 */
export function pipelineValue(fees: Fee[]): PipelineValue {
  const overall = new Map<string, number>();
  let count = 0;
  const byStatus = OPEN_PIPELINE_STATUSES.map(status => {
    const totals = new Map<string, number>();
    let statusCount = 0;
    let unpriced = 0;
    for (const fee of fees) {
      if (fee.status !== status) continue;
      statusCount++;
      const total = fee.pricing?.grand_total;
      const currency = fee.pricing?.config?.currency;
      if (typeof total !== 'number' || !Number.isFinite(total) || !currency) {
        unpriced++;
        continue;
      }
      addTo(totals, currency, total);
      addTo(overall, currency, total);
    }
    count += statusCount;
    return { status, count: statusCount, unpriced, totals: toList(totals) };
  });
  return { byStatus, totals: toList(overall), count };
}
