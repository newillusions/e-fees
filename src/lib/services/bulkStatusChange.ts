// Bulk project status change: plan (dry run), run (one project at a time, never
// half-changed) and undo. All side effects go through injected deps so the same
// code runs against the real Tauri commands and against an in-memory fake in tests.
//
// Per project the order is the same as the single-project flow in ProjectModal:
// folder move first, then the database write, then the fee cascade. A project is
// never left with only one of folder/status changed: if the second step fails the
// first is reversed.
import type { Fee, Project } from '../../types';
import { cascadableFees, suggestedFeeStatusForProject } from '../utils/statusCascade';
import { resolveLossReason } from '../utils/lossReason';
import { getFolderForStatus } from '../api/folderManagement';

export type FolderOutcome =
  | 'move'
  | 'same'
  | 'missing'
  | 'target_exists'
  | 'no_template'
  | 'invalid';

export interface FolderPlan {
  outcome: FolderOutcome;
  from_dir?: string | null;
  to_dir?: string | null;
  reason?: string | null;
}

export interface ProjectPatch {
  status: string;
  loss_reason?: string;
}

export interface BulkDeps {
  previewFolderMove(projectNumber: string, status: string): Promise<FolderPlan>;
  moveFolder(projectNumber: string, status: string): Promise<{ success: boolean; message: string }>;
  updateProject(key: string, patch: ProjectPatch): Promise<void>;
  updateFeeStatus(feeId: string, status: string): Promise<void>;
  /** Writes one activity_log row. A PROJECT row that cannot be written must throw: the change is then reversed. Fee rows are logged by feesActions, so the real dep may ignore them. */
  logStatusChange(
    entity: 'project' | 'fee',
    id: string,
    name: string,
    oldStatus: string,
    newStatus: string,
    metadata?: Record<string, unknown>
  ): Promise<void>;
}

export interface FeeChange {
  id: string;
  name: string;
  oldStatus: string;
  newStatus: string;
  /** Fee is stage-locked (Sent/Accepted). A status-only change is allowed on it. */
  locked: boolean;
}

export interface PlanRow {
  project: Project;
  key: string;
  number: string;
  name: string;
  oldStatus: string;
  newStatus: string;
  folder: FolderPlan | null;
  fees: FeeChange[];
  /** No project folder exists: only the status changes (row starts unticked). */
  statusOnly?: boolean;
  blockedReason?: string;
}

export type RowState = 'changed' | 'failed' | 'blocked' | 'skipped';

export interface RowResult {
  key: string;
  number: string;
  name: string;
  oldStatus: string;
  newStatus: string;
  state: RowState;
  message: string;
  folderMoved: boolean;
  /** loss_reason before the change, only set when this change wrote loss_reason. */
  oldLossReason?: string | null;
  wroteLossReason: boolean;
  feeChanges: FeeChange[];
  warnings: string[];
}

export interface BatchResult {
  batchId: string;
  results: RowResult[];
}

const bare = (id: string) => (id.includes(':') ? id.slice(id.indexOf(':') + 1) : id);
const LOCK_STATUSES = ['Sent', 'Accepted'];

function isLocked(fee: Fee): boolean {
  return fee.stage_locked ?? LOCK_STATUSES.includes(fee.status);
}

export async function planBulkStatusChange(
  projects: Project[],
  newStatus: string,
  allFees: Fee[],
  deps: BulkDeps
): Promise<PlanRow[]> {
  const rows: PlanRow[] = [];
  for (const project of projects) {
    const number = project.number?.id ?? project.project_number ?? '';
    const row: PlanRow = {
      project,
      key: bare(project.id ?? ''),
      number,
      name: project.name,
      oldStatus: project.status,
      newStatus,
      folder: null,
      fees: cascadableFees(
        allFees.filter(f => bare(String(f.project_id)) === bare(project.id ?? '')),
        suggestedFeeStatusForProject(newStatus)
      ).map(f => ({
        id: f.id ?? '',
        name: f.name,
        oldStatus: f.status,
        newStatus: suggestedFeeStatusForProject(newStatus),
        locked: isLocked(f)
      }))
    };
    if (project.status === newStatus) {
      row.blockedReason = `Already ${newStatus}`;
    } else if (!number) {
      row.blockedReason = 'Project has no number, so its folder cannot be found';
    } else {
      try {
        row.folder = await deps.previewFolderMove(number, newStatus);
        if (row.folder.outcome === 'missing') {
          row.statusOnly = true;
        } else if (row.folder.outcome !== 'move' && row.folder.outcome !== 'same') {
          row.blockedReason = row.folder.reason ?? `Folder cannot be moved (${row.folder.outcome})`;
        }
      } catch (e) {
        row.blockedReason = `Folder check failed: ${errText(e)}`;
      }
    }
    rows.push(row);
  }
  return rows;
}

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export interface RunOptions {
  batchId: string;
  note?: string;
  lossReason?: string;
  /** Project numbers the user unticked in the dialog. */
  excluded?: Set<string>;
}

type Progress = (done: number, total: number, current: RowResult) => void;

function baseResult(row: PlanRow): RowResult {
  return {
    key: row.key,
    number: row.number,
    name: row.name,
    oldStatus: row.oldStatus,
    newStatus: row.newStatus,
    state: 'failed',
    message: '',
    folderMoved: false,
    wroteLossReason: false,
    feeChanges: [],
    warnings: []
  };
}

/** Move a folder; true only when it is where it should be afterwards. */
async function tryMove(
  deps: BulkDeps,
  number: string,
  status: string
): Promise<{ ok: boolean; message: string }> {
  try {
    const r = await deps.moveFolder(number, status);
    return { ok: r.success, message: r.message };
  } catch (e) {
    return { ok: false, message: errText(e) };
  }
}

export async function runBulkStatusChange(
  rows: PlanRow[],
  opts: RunOptions,
  deps: BulkDeps,
  onProgress?: Progress
): Promise<BatchResult> {
  const results: RowResult[] = [];
  const meta = (extra: Record<string, unknown> = {}) => ({
    batch_id: opts.batchId,
    ...(opts.note?.trim() ? { note: opts.note.trim() } : {}),
    ...extra
  });

  for (const row of rows) {
    const res = baseResult(row);
    if (row.blockedReason) {
      res.state = 'blocked';
      res.message = row.blockedReason;
    } else if (opts.excluded?.has(row.number)) {
      res.state = 'skipped';
      res.message = 'Unticked';
    } else {
      await changeOne(row, res, opts, deps, meta);
    }
    results.push(res);
    onProgress?.(results.length, rows.length, res);
  }
  return { batchId: opts.batchId, results };
}

async function changeOne(
  row: PlanRow,
  res: RowResult,
  opts: RunOptions,
  deps: BulkDeps,
  meta: (extra?: Record<string, unknown>) => Record<string, unknown>
): Promise<void> {
  const { number, oldStatus, newStatus } = row;

  // 0. A status-only row is checked again now: a folder may have appeared since the preview.
  if (row.statusOnly) {
    try {
      const now = await deps.previewFolderMove(number, newStatus);
      if (now.outcome !== 'missing') {
        row.folder = now;
        row.statusOnly = false;
        if (now.outcome !== 'move' && now.outcome !== 'same') {
          res.message = `Folder check changed since the preview: ${now.reason ?? now.outcome}`;
          return;
        }
      }
    } catch (e) {
      res.message = `Folder check failed: ${errText(e)}`;
      return;
    }
  }

  // 1. Folder
  if (
    row.folder?.outcome === 'same' &&
    getFolderForStatus(oldStatus) !== getFolderForStatus(newStatus)
  ) {
    // Already in the destination, but the single dialog still calls move_project_folder here:
    // it syncs the project's folder field and re-runs the award setup. A failure is a warning.
    const sync = await tryMove(deps, number, newStatus);
    if (!sync.ok) res.warnings.push(`Folder sync: ${sync.message}`);
  }
  if (row.folder?.outcome === 'move') {
    const moved = await tryMove(deps, number, newStatus);
    if (!moved.ok) {
      // The move may have landed and failed afterwards (award setup). Put it back.
      let note = '';
      try {
        const now = await deps.previewFolderMove(number, newStatus);
        if (now.outcome === 'same') {
          const back = await tryMove(deps, number, oldStatus);
          note = back.ok
            ? ' (folder put back)'
            : ` - NEEDS ATTENTION: folder is in ${newStatus} location, move back failed: ${back.message}`;
        }
      } catch {
        note = ' - could not confirm where the folder is';
      }
      res.message = `Folder move failed: ${moved.message}${note}`;
      return;
    }
    res.folderMoved = true;
  }

  // 2. Status (and loss reason)
  const reason = resolveLossReason(newStatus, opts.lossReason, row.project.loss_reason);
  const patch: ProjectPatch = { status: newStatus };
  if (reason !== undefined) patch.loss_reason = reason;
  try {
    await deps.updateProject(row.key, patch);
  } catch (e) {
    let note = '';
    if (res.folderMoved) {
      const back = await tryMove(deps, number, oldStatus);
      note = back.ok
        ? ' (folder put back)'
        : ` - NEEDS ATTENTION: folder is in the ${newStatus} location, move back failed: ${back.message}`;
      if (back.ok) res.folderMoved = false;
    }
    res.message = `Status update failed: ${errText(e)}${note}`;
    return;
  }
  // The project's log row is part of the change: if it cannot be written the whole
  // change is reversed (status, loss reason, folder), so no change goes unlogged.
  try {
    await deps.logStatusChange('project', row.key, row.name, oldStatus, newStatus, meta());
  } catch (e) {
    const undoPatch: ProjectPatch = { status: oldStatus };
    if (reason !== undefined) undoPatch.loss_reason = row.project.loss_reason ?? '';
    let note = '';
    try {
      await deps.updateProject(row.key, undoPatch);
    } catch (e2) {
      note = ` - NEEDS ATTENTION: status is ${newStatus} but could not be restored: ${errText(e2)}`;
    }
    if (res.folderMoved && !note) {
      const back = await tryMove(deps, number, oldStatus);
      note = back.ok
        ? ' (reversed)'
        : ` - NEEDS ATTENTION: folder move back failed: ${back.message}`;
      if (back.ok) res.folderMoved = false;
    }
    res.message = `Activity log write failed: ${errText(e)}${note}`;
    return;
  }
  if (reason !== undefined) {
    res.wroteLossReason = true;
    res.oldLossReason = row.project.loss_reason ?? '';
  }

  // 3. Fee cascade (same as the single flow: a fee failure is a warning, the project stays changed)
  for (const fee of row.fees) {
    try {
      await deps.updateFeeStatus(fee.id, fee.newStatus);
      res.feeChanges.push(fee);
      await deps.logStatusChange(
        'fee',
        bare(fee.id),
        fee.name,
        fee.oldStatus,
        fee.newStatus,
        meta({ project: number })
      );
    } catch (e) {
      res.warnings.push(`Proposal ${fee.name} not updated: ${errText(e)}`);
    }
  }

  res.state = 'changed';
  res.message = res.folderMoved
    ? `Moved to ${row.folder?.to_dir}`
    : row.statusOnly
      ? 'Status changed (no folder found)'
      : 'Status changed';
}

/** Put every changed project (and its fees) back exactly as it was. */
export async function undoBatch(
  batch: BatchResult,
  deps: BulkDeps,
  onProgress?: Progress
): Promise<BatchResult> {
  const results: RowResult[] = [];
  const changed = batch.results.filter(r => r.state === 'changed');
  for (const orig of changed) {
    const res: RowResult = {
      ...orig,
      oldStatus: orig.newStatus,
      newStatus: orig.oldStatus,
      state: 'failed',
      message: '',
      folderMoved: false,
      feeChanges: [],
      warnings: []
    };
    const meta = { batch_id: batch.batchId, undo: true };

    // Folder first (mirror of the forward order), then status; reverse the folder if status fails.
    let movedBack = false;
    if (orig.folderMoved) {
      const back = await tryMove(deps, orig.number, orig.oldStatus);
      if (!back.ok) {
        res.message = `Folder move back failed: ${back.message}`;
        results.push(res);
        onProgress?.(results.length, changed.length, res);
        continue;
      }
      movedBack = true;
      res.folderMoved = true;
    }
    const patch: ProjectPatch = { status: orig.oldStatus };
    if (orig.wroteLossReason) patch.loss_reason = orig.oldLossReason ?? '';
    try {
      await deps.updateProject(orig.key, patch);
    } catch (e) {
      let note = '';
      if (movedBack) {
        const fwd = await tryMove(deps, orig.number, orig.newStatus);
        note = fwd.ok
          ? ' (folder left where the status says)'
          : ` - NEEDS ATTENTION: ${fwd.message}`;
        if (fwd.ok) res.folderMoved = false;
      }
      res.message = `Status restore failed: ${errText(e)}${note}`;
      results.push(res);
      onProgress?.(results.length, changed.length, res);
      continue;
    }
    try {
      await deps.logStatusChange(
        'project',
        orig.key,
        orig.name,
        orig.newStatus,
        orig.oldStatus,
        meta
      );
    } catch (e) {
      // The restore itself is done; a missing log row must not stop the rest of the undo.
      res.warnings.push(`Activity log row not written for the undo: ${errText(e)}`);
    }
    for (const fee of orig.feeChanges) {
      try {
        await deps.updateFeeStatus(fee.id, fee.oldStatus);
        res.feeChanges.push({ ...fee, oldStatus: fee.newStatus, newStatus: fee.oldStatus });
        await deps.logStatusChange(
          'fee',
          bare(fee.id),
          fee.name,
          fee.newStatus,
          fee.oldStatus,
          meta
        );
      } catch (e) {
        res.warnings.push(`Proposal ${fee.name} not restored: ${errText(e)}`);
      }
    }
    res.state = 'changed';
    res.message = 'Restored';
    results.push(res);
    onProgress?.(results.length, changed.length, res);
  }
  return { batchId: batch.batchId, results };
}
