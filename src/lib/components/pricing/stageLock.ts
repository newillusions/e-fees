/**
 * Stage lock: a fee that was issued (Sent) or accepted rejects pricing/stage
 * edits until a new revision is created or the lock is explicitly released.
 * Mirrors `stage_lock_active` in e-fees-core (models/fee.rs).
 */
import type { Fee } from '../../../types';

export const STAGE_LOCK_STATUSES = ['Sent', 'Accepted'] as const;

/** Explicit `stage_locked` flag wins; otherwise locked once Sent/Accepted. */
export function isStageLocked(
  fee: Pick<Fee, 'status'> & { stage_locked?: boolean | null }
): boolean {
  if (fee.stage_locked === true || fee.stage_locked === false) return fee.stage_locked;
  return (STAGE_LOCK_STATUSES as readonly string[]).includes(fee.status as string);
}
