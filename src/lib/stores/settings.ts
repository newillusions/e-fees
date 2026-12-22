import { writable } from 'svelte/store';
import { invoke } from '@tauri-apps/api/core';
import { logger } from '../services/logger';

const settingsLogger = logger.child({ component: 'SettingsStore' });

/**
 * Settings interface returned by get_settings command (public/safe version).
 *
 * **Security:** Password is never exposed to the frontend. The `has_password`
 * boolean indicates whether a password is configured without revealing the value.
 */
/** A named role rate on the rate card (e.g. "Senior Engineer" at 1,200). */
export interface RoleRate {
  name: string;
  rate: number;
}

/** Validate a rate card. Returns an error message, or null when acceptable. */
export function validateRoleRates(rates: RoleRate[] | undefined): string | null {
  if (!rates) return null;
  const seen = new Set<string>();
  for (const r of rates) {
    const name = r.name?.trim() ?? '';
    if (!name) return 'Role rate name must not be empty';
    if (/[;:"\r\n]/.test(name)) return `Role rate name '${name}' contains an invalid character`;
    if (typeof r.rate !== 'number' || !Number.isFinite(r.rate) || r.rate < 0) {
      return `Role rate for '${name}' must be zero or more`;
    }
    const key = name.toLowerCase();
    if (seen.has(key)) return `Role rate '${name}' is listed twice`;
    seen.add(key);
  }
  return null;
}

export interface AppSettingsPublic {
  surrealdb_url?: string;
  surrealdb_ns?: string;
  surrealdb_db?: string;
  surrealdb_user?: string;
  /** Indicates whether a password is configured (password value is never exposed) */
  has_password: boolean;
  staff_name?: string;
  staff_email?: string;
  staff_phone?: string;
  staff_position?: string;
  project_folder_path?: string;
  /** Development mode - enables verbose logging for debugging */
  dev_mode?: boolean;
  /** Log level - "off", "info", "debug", "trace" */
  log_level?: string;
  /** Days after a proposal is sent before it needs a follow-up (1-365, default 14) */
  follow_up_days?: number;
  /** Days a proposal stays valid after issue (1-365, default 30) */
  validity_days?: number;
  /** Rate card: named role rates used to fill post-contract item rates */
  role_rates?: RoleRate[];
  /** Clause library: address (only when it differs from the built-in one) and personal access key */
  scope_api_url?: string;
  scope_api_key?: string;
}

/**
 * Settings interface for save_settings command (includes password for saving).
 *
 * This is used when sending settings to the backend for persistence.
 * The password field is optional - if not provided, the existing password is preserved.
 */
export interface AppSettings {
  surrealdb_url?: string;
  surrealdb_ns?: string;
  surrealdb_db?: string;
  surrealdb_user?: string;
  /** Password value for saving - only sent when user explicitly enters a new password */
  surrealdb_pass?: string;
  staff_name?: string;
  staff_email?: string;
  staff_phone?: string;
  staff_position?: string;
  project_folder_path?: string;
  /** Development mode - enables verbose logging for debugging */
  dev_mode?: boolean;
  /** Log level - "off", "info", "debug", "trace" */
  log_level?: string;
  /** Days after a proposal is sent before it needs a follow-up (1-365, default 14) */
  follow_up_days?: number;
  /** Days a proposal stays valid after issue (1-365, default 30) */
  validity_days?: number;
  /** Rate card: named role rates used to fill post-contract item rates */
  role_rates?: RoleRate[];
  /** Clause library: address (only when it differs from the built-in one) and personal access key */
  scope_api_url?: string;
  scope_api_key?: string;
}

/** Defaults and bounds for the proposal day settings. */
export const DEFAULT_FOLLOW_UP_DAYS = 14;
export const DEFAULT_VALIDITY_DAYS = 60;
export const MIN_DAY_SETTING = 1;
export const MAX_DAY_SETTING = 365;

/** True when `value` is an integer within 1-365. */
export function isValidDayCount(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isInteger(value) &&
    value >= MIN_DAY_SETTING &&
    value <= MAX_DAY_SETTING
  );
}

/**
 * Validate a day-count setting. Returns an error message, or null when the
 * value is acceptable. `undefined` is acceptable: the default applies.
 */
export function validateDayCount(label: string, value: unknown): string | null {
  if (value === undefined) return null;
  if (isValidDayCount(value)) return null;
  return `${label} must be a whole number of days between ${MIN_DAY_SETTING} and ${MAX_DAY_SETTING}`;
}

/** Follow-up and validity days with defaults applied for unset or invalid values. */
export function resolveDaySettings(
  settings: Pick<AppSettingsPublic, 'follow_up_days' | 'validity_days'>
): { followUpDays: number; validityDays: number } {
  return {
    followUpDays: isValidDayCount(settings.follow_up_days)
      ? settings.follow_up_days
      : DEFAULT_FOLLOW_UP_DAYS,
    validityDays: isValidDayCount(settings.validity_days)
      ? settings.validity_days
      : DEFAULT_VALIDITY_DAYS
  };
}

// Settings store - holds the public settings (without password)
export const settingsStore = writable<AppSettingsPublic>({ has_password: false });
export const settingsLoading = writable<boolean>(false);
export const settingsError = writable<string | null>(null);

// Settings actions
export const settingsActions = {
  /**
   * Load settings from the backend.
   * Returns public settings (password is never exposed, only has_password flag).
   */
  async load() {
    settingsLoading.set(true);
    settingsError.set(null);

    try {
      const settings = await invoke<AppSettingsPublic>('get_settings');
      settingsStore.set(settings);
    } catch (error) {
      const errorMessage = error?.toString() || 'Failed to load settings';
      settingsError.set(errorMessage);
      settingsLogger.error('Failed to load settings', { error });
    } finally {
      settingsLoading.set(false);
    }
  },

  /**
   * Save settings to the backend.
   * Accepts full settings including password for persistence.
   * After save, refreshes the store with public settings (without password).
   */
  async save(settings: AppSettings) {
    settingsLoading.set(true);
    settingsError.set(null);

    try {
      const dayError =
        validateDayCount('Follow-up days', settings.follow_up_days) ??
        validateDayCount('Validity days', settings.validity_days) ??
        validateRoleRates(settings.role_rates);
      if (dayError) throw new Error(dayError);
      await invoke<string>('save_settings', { settings });
      // Reload public settings after save to update store
      const publicSettings = await invoke<AppSettingsPublic>('get_settings');
      settingsStore.set(publicSettings);
      return true;
    } catch (error) {
      const errorMessage = error?.toString() || 'Failed to save settings';
      settingsError.set(errorMessage);
      settingsLogger.error('Failed to save settings', { error });
      throw error;
    } finally {
      settingsLoading.set(false);
    }
  }
};

// Export convenience functions
export const loadSettings = () => settingsActions.load();
export const saveSettings = (settings: AppSettings) => settingsActions.save(settings);
