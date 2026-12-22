// Load every remaining page of a paginated store, so a "select all in this filter"
// covers all matching rows and not only the pages that happened to be loaded.

interface PagedActions {
  getState(): { pagination: { hasMore: boolean } };
  loadNextPage(): Promise<void>;
}

export interface LoadAllResult {
  /** True when no page is left to load. */
  complete: boolean;
  pagesLoaded: number;
}

export async function loadAllPages(actions: PagedActions, maxPages = 200): Promise<LoadAllResult> {
  let pagesLoaded = 0;
  while (actions.getState().pagination.hasMore) {
    if (pagesLoaded >= maxPages) return { complete: false, pagesLoaded };
    try {
      await actions.loadNextPage();
    } catch {
      return { complete: false, pagesLoaded };
    }
    pagesLoaded++;
  }
  return { complete: true, pagesLoaded };
}
