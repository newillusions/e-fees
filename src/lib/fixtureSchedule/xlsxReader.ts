import { unzipSync, strFromU8 } from 'fflate';

// Minimal read-only .xlsx reader: sheet names plus the cached value of every
// cell (formula cells give their stored result). It exists because exceljs's
// reader never finishes on a real issued schedule inside the Tauri WKWebView
// (it completes in ~100 ms under Node), and a schedule import only needs
// values. The zip is inflated synchronously with fflate (MIT) and only the
// parts that carry values are read; styles, pivots, drawings and printer
// settings are never touched. Nothing is written back to the source file.
//
// A workbook is untrusted input, so every size is bounded (see ReadLimits).

export type CellValue = string | number | null;

export interface SheetGrid {
  name: string;
  hidden: boolean;
  rowCount: number; // highest 1-based row index holding a value
  rowIndexes: number[]; // ascending 1-based indexes of rows that hold a value
  cell(row: number, col: number): CellValue; // 1-based
  rowCells(row: number): Array<[col: number, value: CellValue]>;
}

export class XlsxReadError extends Error {}

// Bounds that keep a crafted workbook (huge row reference, deflate bomb,
// millions of cells) from hanging or exhausting the webview.
export interface ReadLimits {
  maxFileBytes: number; // the .xlsx file itself
  maxEntryBytes: number; // inflated size of any one part we read
  maxTotalBytes: number; // inflated size of all parts we read
  maxCells: number; // cell elements across all sheets
}

const MIB = 1024 * 1024;

export const DEFAULT_LIMITS: ReadLimits = {
  maxFileBytes: 25 * MIB,
  maxEntryBytes: 50 * MIB,
  maxTotalBytes: 100 * MIB,
  maxCells: 200_000
};

// Excel's own sheet limits.
export const MAX_ROW = 1_048_576;
export const MAX_COL = 16_384;

const mb = (n: number) => `${Math.round((n / MIB) * 10) / 10} MB`;

const WANTED =
  /^xl\/(workbook\.xml|_rels\/workbook\.xml\.rels|sharedStrings\.xml|worksheets\/[^/]+\.xml)$/;

function parseXml(text: string, what: string): Document {
  const doc = new DOMParser().parseFromString(text, 'application/xml');
  if (doc.getElementsByTagName('parsererror').length > 0) {
    throw new XlsxReadError(`${what} is not valid XML`);
  }
  return doc;
}

// "AB12" -> { col: 28, row: 12 }; null when malformed or outside Excel's grid.
export function decodeRef(ref: string): { col: number; row: number } | null {
  const m = /^([A-Z]{1,3})(\d{1,7})$/.exec(ref.toUpperCase());
  if (!m) return null;
  let col = 0;
  for (const ch of m[1]) col = col * 26 + (ch.charCodeAt(0) - 64);
  const row = Number(m[2]);
  if (col < 1 || col > MAX_COL || row < 1 || row > MAX_ROW) return null;
  return { col, row };
}

// Text of an <si>/<is> element: every <t>, skipping phonetic runs (<rPh>).
function richText(el: Element): string {
  let out = '';
  const walk = (node: Element) => {
    for (const child of Array.from(node.children)) {
      if (child.localName === 'rPh') continue;
      if (child.localName === 't') out += child.textContent ?? '';
      else walk(child);
    }
  };
  walk(el);
  return out;
}

function readSharedStrings(files: Record<string, Uint8Array>): string[] {
  const raw = files['xl/sharedStrings.xml'];
  if (!raw) return [];
  const doc = parseXml(strFromU8(raw), 'sharedStrings.xml');
  return Array.from(doc.getElementsByTagName('si')).map(richText);
}

function readSheet(
  xml: string,
  shared: string[],
  name: string,
  hidden: boolean,
  budget: { cells: number }
): SheetGrid {
  const doc = parseXml(xml, `sheet "${name}"`);
  const cellEls = Array.from(doc.getElementsByTagName('c'));
  budget.cells -= cellEls.length;
  if (budget.cells < 0) {
    throw new XlsxReadError('workbook has too many cells to import');
  }
  const rows = new Map<number, Map<number, CellValue>>();
  let maxRow = 0;
  for (const c of cellEls) {
    const ref = c.getAttribute('r') ?? '';
    const pos = decodeRef(ref);
    if (!pos) {
      if (ref !== '') {
        throw new XlsxReadError(
          `sheet "${name}" has an invalid or out-of-range cell reference "${ref.slice(0, 20)}"`
        );
      }
      continue;
    }
    const t = c.getAttribute('t');
    const vEl = Array.from(c.children).find(ch => ch.localName === 'v');
    let value: CellValue = null;
    if (t === 'inlineStr') {
      const is = Array.from(c.children).find(ch => ch.localName === 'is');
      value = is ? richText(is) : null;
    } else if (vEl) {
      const text = vEl.textContent ?? '';
      if (t === 's') value = shared[Number(text)] ?? null;
      else if (t === 'str') value = text;
      else if (t === 'b') value = text === '1' ? 'TRUE' : 'FALSE';
      else if (t === 'e')
        value = null; // formula error result, e.g. #N/A
      else {
        const n = Number(text);
        value = text.trim() !== '' && Number.isFinite(n) ? n : null;
      }
    }
    if (typeof value === 'string') value = value.trim() === '' ? null : value.trim();
    if (value === null) continue;
    let row = rows.get(pos.row);
    if (!row) rows.set(pos.row, (row = new Map()));
    row.set(pos.col, value);
    if (pos.row > maxRow) maxRow = pos.row;
  }
  return {
    name,
    hidden,
    rowCount: maxRow,
    rowIndexes: Array.from(rows.keys()).sort((a, b) => a - b),
    cell: (r, c) => rows.get(r)?.get(c) ?? null,
    rowCells: r => Array.from(rows.get(r)?.entries() ?? []).sort((a, b) => a[0] - b[0])
  };
}

function resolveTarget(target: string): string {
  return target.startsWith('/') ? target.slice(1) : `xl/${target}`;
}

function inflateWanted(bytes: Uint8Array, limits: ReadLimits): Record<string, Uint8Array> {
  let total = 0;
  try {
    return unzipSync(bytes, {
      filter: f => {
        if (!WANTED.test(f.name)) return false;
        // originalSize comes from the zip directory; checked before anything is inflated.
        if (f.originalSize > limits.maxEntryBytes) {
          throw new XlsxReadError(
            `"${f.name}" inflates to ${mb(f.originalSize)}, over the ${mb(limits.maxEntryBytes)} limit`
          );
        }
        total += f.originalSize;
        if (total > limits.maxTotalBytes) {
          throw new XlsxReadError(
            `workbook inflates to more than ${mb(limits.maxTotalBytes)}, over the limit`
          );
        }
        return true;
      }
    });
  } catch (e) {
    if (e instanceof XlsxReadError) throw e;
    throw new XlsxReadError(
      `not a valid .xlsx (zip) file: ${e instanceof Error ? e.message : String(e)}`
    );
  }
}

export function readWorkbook(
  data: ArrayBuffer | Uint8Array,
  limits: ReadLimits = DEFAULT_LIMITS
): SheetGrid[] {
  const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
  if (bytes.byteLength > limits.maxFileBytes) {
    throw new XlsxReadError(
      `file is ${mb(bytes.byteLength)}, over the ${mb(limits.maxFileBytes)} import limit`
    );
  }
  const files = inflateWanted(bytes, limits);
  if (!files['xl/workbook.xml'] || !files['xl/_rels/workbook.xml.rels']) {
    throw new XlsxReadError('not an .xlsx workbook (xl/workbook.xml missing)');
  }
  const rels = new Map<string, string>();
  for (const r of Array.from(
    parseXml(strFromU8(files['xl/_rels/workbook.xml.rels']), 'workbook rels').getElementsByTagName(
      'Relationship'
    )
  )) {
    rels.set(r.getAttribute('Id') ?? '', resolveTarget(r.getAttribute('Target') ?? ''));
  }
  const shared = readSharedStrings(files);
  const budget = { cells: limits.maxCells };
  const sheets: SheetGrid[] = [];
  const wb = parseXml(strFromU8(files['xl/workbook.xml']), 'workbook.xml');
  for (const s of Array.from(wb.getElementsByTagName('sheet'))) {
    const rid =
      s.getAttributeNS(
        'http://schemas.openxmlformats.org/officeDocument/2006/relationships',
        'id'
      ) ??
      s.getAttribute('r:id') ??
      '';
    const path = rels.get(rid);
    const raw = path ? files[path] : undefined;
    if (!raw) continue; // chartsheets and other non-worksheet parts
    const state = s.getAttribute('state');
    sheets.push(
      readSheet(
        strFromU8(raw),
        shared,
        s.getAttribute('name') ?? path ?? '',
        state === 'hidden' || state === 'veryHidden',
        budget
      )
    );
  }
  return sheets;
}
