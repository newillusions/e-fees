/**
 * Fee presets: named templates of stages, stage percentages and disciplines.
 *
 * A preset deliberately holds NO amounts (no internal cost, no target fee) and
 * no company, so it can be applied to any new fee. Persisted under a single
 * localStorage key.
 */
import type {
  Discipline,
  PaymentSchedule,
  PostContractItem,
  PricingCell,
  ReimbursableCost,
  Stage
} from '../../types/database';

export const FEE_PRESETS_KEY = 'efees.feePresets';

export interface FeePresetStage {
  name: string;
  code: string;
  percentage: number;
  order: number;
  is_post_contract: boolean;
}

export interface FeePresetDiscipline {
  name: string;
  code: string;
  percentage: number;
  order: number;
}

export interface FeePreset {
  name: string;
  stages: FeePresetStage[];
  disciplines: FeePresetDiscipline[];
}

type StorageLike = Pick<Storage, 'getItem' | 'setItem'>;

function defaultStorage(): StorageLike | null {
  return typeof localStorage === 'undefined' ? null : localStorage;
}

/** Build a preset from a fee's stages/disciplines, dropping ids and all amounts. */
export function buildPreset(name: string, stages: Stage[], disciplines: Discipline[]): FeePreset {
  const trimmed = name.trim();
  if (!trimmed) throw new Error('Preset name is required');
  return {
    name: trimmed,
    stages: stages.map(s => ({
      name: s.name,
      code: s.code,
      percentage: s.percentage,
      order: s.order,
      is_post_contract: s.is_post_contract
    })),
    disciplines: disciplines.map(d => ({
      name: d.name,
      code: d.code,
      percentage: d.percentage,
      order: d.order
    }))
  };
}

/** Turn a preset into fresh stages/disciplines with new ids. */
export function applyPreset(preset: FeePreset): { stages: Stage[]; disciplines: Discipline[] } {
  const uid = () =>
    typeof crypto !== 'undefined' && 'randomUUID' in crypto
      ? crypto.randomUUID()
      : Math.random().toString(36).slice(2);
  return {
    stages: preset.stages.map(s => ({ ...s, id: uid() })),
    disciplines: preset.disciplines.map(d => ({ ...d, id: uid() }))
  };
}

/** Fee data keyed to stage/discipline ids, which an applied preset replaces. */
export interface PresetDependentData {
  cells: PricingCell[];
  reimbursableCosts: ReimbursableCost[];
  paymentSchedule: PaymentSchedule;
  postContractItems: PostContractItem[];
}

/**
 * What applying a preset would throw away. Applying gives every stage and
 * discipline a new id, so cells, cost lines, payment milestones and
 * post-contract items keyed to the old ids can no longer be kept. Plain cells
 * regenerate from the percentages; only manual overrides are real data, so
 * only those count. Returns one phrase per kind of data that would be lost;
 * empty means the preset can be applied without asking.
 */
export function presetResetSummary(data: PresetDependentData): string[] {
  const overrides = data.cells.filter(c => c.override_amount !== undefined).length;
  const entries = data.paymentSchedule.entries.length;
  const items = data.postContractItems.filter(i => i.amount > 0 || i.rate > 0).length;
  const parts: string[] = [];
  if (overrides) parts.push(`${overrides} manual cell override${overrides === 1 ? '' : 's'}`);
  if (data.reimbursableCosts.length) {
    const n = data.reimbursableCosts.length;
    parts.push(`${n} reimbursable cost line${n === 1 ? '' : 's'}`);
  }
  if (entries) parts.push(`${entries} payment schedule entr${entries === 1 ? 'y' : 'ies'}`);
  if (items) parts.push(`${items} priced post-contract item${items === 1 ? '' : 's'}`);
  return parts;
}

export function loadPresets(storage: StorageLike | null = defaultStorage()): FeePreset[] {
  if (!storage) return [];
  try {
    const raw = storage.getItem(FEE_PRESETS_KEY);
    const parsed = raw ? JSON.parse(raw) : [];
    return Array.isArray(parsed)
      ? parsed.filter(
          p =>
            p &&
            typeof p.name === 'string' &&
            Array.isArray(p.stages) &&
            Array.isArray(p.disciplines)
        )
      : [];
  } catch {
    return [];
  }
}

/** Save a preset; a preset with the same name (case-insensitive) is replaced. */
export function savePreset(
  preset: FeePreset,
  storage: StorageLike | null = defaultStorage()
): FeePreset[] {
  const rest = loadPresets(storage).filter(p => p.name.toLowerCase() !== preset.name.toLowerCase());
  const next = [...rest, preset];
  storage?.setItem(FEE_PRESETS_KEY, JSON.stringify(next));
  return next;
}
