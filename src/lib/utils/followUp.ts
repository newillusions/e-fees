import type { Fee } from '../../types/database';

const MS_PER_DAY = 86_400_000;

/** Parse an ISO date (YYYY-MM-DD, or a full ISO timestamp) to a UTC day number; null if invalid. */
function toDayNumber(value: string | Date): number | null {
  const date = typeof value === 'string' ? new Date(value.slice(0, 10)) : value;
  const ms =
    typeof value === 'string'
      ? date.getTime()
      : Date.UTC(date.getUTCFullYear(), date.getUTCMonth(), date.getUTCDate());
  return Number.isNaN(ms) ? null : Math.floor(ms / MS_PER_DAY);
}

/**
 * Fees awaiting a client reply that are due a follow-up: status Sent or
 * Negotiation, with `sent_at` strictly more than `thresholdDays` days before
 * `today`. Fees with a missing or unparseable `sent_at` are excluded. Result is
 * ordered oldest `sent_at` first; the input is not mutated.
 */
export function followUpDue(
  fees: Fee[],
  today: string | Date,
  thresholdDays: number
): Fee[] {
  const todayDay = toDayNumber(today);
  if (todayDay === null) return [];

  const due: { fee: Fee; day: number }[] = [];
  for (const fee of fees) {
    if (fee.status !== 'Sent' && fee.status !== 'Negotiation') continue;
    if (!fee.sent_at) continue;
    const day = toDayNumber(fee.sent_at);
    if (day === null) continue;
    if (todayDay - day > thresholdDays) due.push({ fee, day });
  }
  return due.sort((a, b) => a.day - b.day).map(d => d.fee);
}
