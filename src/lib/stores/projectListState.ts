// Filter state of the Projects list, kept across navigation so filters stay
// while the user works elsewhere and comes back.
import { writable } from 'svelte/store';

export interface ProjectListState {
  searchQuery: string;
  country: string;
  city: string;
  statuses: string[];
  dateFrom: string;
  dateTo: string;
  client: string;
  year: string;
  idleDays: number;
  sort: '' | 'activity-asc' | 'activity-desc';
}

export const projectListState = writable<ProjectListState>({
  searchQuery: '',
  country: '',
  city: '',
  statuses: [],
  dateFrom: '',
  dateTo: '',
  client: '',
  year: '',
  idleDays: 0,
  sort: ''
});
