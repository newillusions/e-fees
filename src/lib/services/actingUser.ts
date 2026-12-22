/**
 * Acting user resolution.
 *
 * Edits are stamped with the staff name from settings. When no name is
 * configured (blank/whitespace/missing) the stored value is `unknown`.
 */

import { get } from 'svelte/store';
import { settingsStore } from '../stores/settings';

export const UNKNOWN_USER = 'unknown';

/** Staff name from settings, or `unknown` when none is configured. */
export function getActingUser(): string {
  const name = get(settingsStore)?.staff_name;
  const trimmed = typeof name === 'string' ? name.trim() : '';
  return trimmed || UNKNOWN_USER;
}
