import type { Revision } from '../../types/database';

// The revision reference (e.g. "RFP") is printed in the proposal's document-control table. It belongs
// to one revision: the newest, which is the one being worked on.

function newestIndex(revisions: Revision[]): number {
  return revisions.reduce(
    (newest, r, i) =>
      newest < 0 || r.revision_number > revisions[newest].revision_number ? i : newest,
    -1
  );
}

export function revisionReferenceOf(revisions: Revision[] | undefined): string {
  const list = revisions ?? [];
  return list[newestIndex(list)]?.reference ?? '';
}

/**
 * `revisions` with `reference` set on the newest entry (removed when blank). A list with no entry
 * gets `first`, and only when there is a reference to record.
 */
export function withRevisionReference(
  revisions: Revision[],
  reference: string,
  first: Revision
): Revision[] {
  const text = reference.trim();
  const at = newestIndex(revisions);
  if (at < 0) return text ? [{ ...first, reference: text }] : [];
  return revisions.map((revision, i) => {
    if (i !== at) return revision;
    const { reference: _, ...rest } = revision;
    return text ? { ...rest, reference: text } : rest;
  });
}
