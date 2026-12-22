/**
 * Decide the `loss_reason` to send with a project status update.
 *
 * - Lost / No Response: the reason entered in StatusChangeModal (trimmed), else
 *   keep whatever is stored (undefined = leave untouched).
 * - Any other status: clear a stored reason ('' is turned into NONE by the
 *   backend); nothing to send when none is stored.
 */
export const LOSS_STATUSES = ['Lost', 'No Response'] as const;

export function resolveLossReason(
  newStatus: string,
  entered: string | undefined,
  existing: string | null | undefined
): string | undefined {
  if ((LOSS_STATUSES as readonly string[]).includes(newStatus)) {
    const trimmed = entered?.trim();
    return trimmed ? trimmed : undefined;
  }
  return existing ? '' : undefined;
}
