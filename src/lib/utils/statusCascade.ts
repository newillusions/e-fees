// Project status -> related fee status rules, shared by the single-project
// StatusChangeModal and the bulk status change so both behave the same.
import type { Fee } from '../../types';

/** Fee statuses that are never cascaded over (already final). */
const TERMINAL_FEE_STATUSES = ['Accepted', 'Rejected', 'No Response', 'Superseded'];

/** Fee status a project status suggests ('' = leave fees alone). */
export function suggestedFeeStatusForProject(newStatus: string): string {
  if (['Awarded', 'Design', 'Construction', 'Completed'].includes(newStatus)) return 'Accepted';
  if (newStatus === 'Cancelled' || newStatus === 'Lost') return 'Rejected';
  if (newStatus === 'No Response') return 'No Response';
  if (newStatus === 'Submitted') return 'Sent';
  // RFP, On Hold, Lead: fees stay as they are (decided by the lead agent 2026-12-22)
  return '';
}

/** Fees the cascade would change: not final, and not already at the target. */
export function cascadableFees(fees: Fee[], suggested: string): Fee[] {
  if (!suggested) return [];
  return fees.filter(f => !TERMINAL_FEE_STATUSES.includes(f.status) && f.status !== suggested);
}
