// Real (Tauri-backed) dependencies for bulkStatusChange. The same commands and
// stores the single-project status change uses: move_project_folder,
// update_project, feesActions.updateStatus and the activity log.
import { invoke } from '@tauri-apps/api/core';
import { moveProjectFolder } from '$lib/api/folderManagement';
import { updateProject } from '$lib/api/projects';
import { feesActions, paginatedProjectsStore } from '$lib/stores';
import { createActivityLog } from '$lib/api/activity';
import { getActingUser } from '$lib/services/actingUser';
import type { Project } from '../../types';
import type { BulkDeps, FolderPlan } from './bulkStatusChange';

export function createBulkDeps(getProject: (key: string) => Project | undefined): BulkDeps {
  return {
    previewFolderMove: (projectNumber, status) =>
      invoke<FolderPlan>('preview_folder_move', { projectNumber, newStatus: status }),

    moveFolder: (projectNumber, status) => moveProjectFolder(projectNumber, status),

    async updateProject(key, patch) {
      await updateProject(key, patch as never);
      const prior = getProject(key);
      if (prior?.id) {
        paginatedProjectsStore.actions.updateItem(prior.id, {
          ...prior,
          status: patch.status as Project['status'],
          ...(patch.loss_reason !== undefined ? { loss_reason: patch.loss_reason || null } : {}),
          time: {
            created_at: prior.time?.created_at ?? new Date().toISOString(),
            updated_at: new Date().toISOString()
          }
        });
      }
    },

    // feesActions.updateStatus writes its own fee activity-log row, so the
    // fee side of logStatusChange below is a no-op.
    async updateFeeStatus(feeId, status) {
      await feesActions.updateStatus(feeId, status);
    },

    // Throws when the row cannot be written: the batch then reverses that project.
    // Batch id and note go in `description`: activity_log.metadata is not FLEXIBLE, so
    // any key in it is rejected by the schema (SurrealDB 4.1.0, verified).
    async logStatusChange(entity, id, name, oldStatus, newStatus, metadata) {
      if (entity === 'fee') return;
      const batch = metadata?.batch_id ? ` (bulk change ${String(metadata.batch_id)}` : '';
      const undo = metadata?.undo ? ', undo' : '';
      const tail = batch ? `${batch}${undo})` : '';
      const note = metadata?.note ? `: ${String(metadata.note)}` : '';
      await createActivityLog({
        action: 'status_change',
        entity_type: 'project',
        entity_id: id,
        entity_name: name,
        description: `Changed project status from "${oldStatus}" to "${newStatus}"${tail}${note}`,
        old_value: oldStatus,
        new_value: newStatus,
        user: getActingUser()
      });
    }
  };
}
