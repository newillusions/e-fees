// Extra project-list filters (client, year, text, idle days) and the
// last-activity sort. They run after the existing search/status/date filters.
import type { Project } from '../../types';

export interface ProjectListFilters {
  statuses: Set<string>;
  client: string;
  /** Four-digit year, matched against the project number (YY-CCCNN). */
  year: string;
  text: string;
  /** Keep only projects with no activity for MORE than this many days (0 = off). */
  idleDays: number;
  sort?: 'activity-asc' | 'activity-desc' | '';
}

const DAY_MS = 86_400_000;

export function daysSinceActivity(project: Project, now: Date): number {
  const ts = project.time?.updated_at;
  const t = ts ? Date.parse(ts) : NaN;
  if (Number.isNaN(t)) return Infinity;
  return Math.floor((now.getTime() - t) / DAY_MS);
}

function projectYear(project: Project): string {
  const yy = project.number?.year ?? Number((project.number?.id ?? '').slice(0, 2));
  return Number.isFinite(yy) && yy > 0 ? String(2000 + yy) : '';
}

function activityTime(project: Project): number {
  const t = Date.parse(project.time?.updated_at ?? '');
  return Number.isNaN(t) ? 0 : t;
}

export function applyProjectListFilters(
  projects: Project[],
  f: ProjectListFilters,
  now: Date,
  getClientName: (ref?: string) => string
): Project[] {
  const text = f.text.trim().toLowerCase();
  const out = projects.filter(p => {
    if (f.statuses.size > 0 && !f.statuses.has(p.status)) return false;
    if (f.client && getClientName(p.client_company) !== f.client) return false;
    if (f.year && projectYear(p) !== f.year) return false;
    if (text) {
      const hay = [p.name, p.name_short, p.number?.id, p.project_number, p.city]
        .filter(Boolean)
        .join(' ')
        .toLowerCase();
      if (!hay.includes(text)) return false;
    }
    if (f.idleDays > 0 && !(daysSinceActivity(p, now) > f.idleDays)) return false;
    return true;
  });
  if (f.sort === 'activity-asc') out.sort((a, b) => activityTime(a) - activityTime(b));
  if (f.sort === 'activity-desc') out.sort((a, b) => activityTime(b) - activityTime(a));
  return out;
}
