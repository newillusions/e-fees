import { readWorkbook, type SheetGrid } from './xlsxReader';
import { toNumber, type FixtureRow } from './model';

// Read-only import of an issued Emittiv lighting-schedule workbook (.xlsx).
// The file is only read; nothing is written back to it.
//
// Header detection is tolerant: headers are normalised (lower case, letters and
// digits only) and matched against alias lists, so "Catalog No", "fxt_pn",
// "P/N" and "Part Number" all map to the same field. The first alias in a
// list wins when a sheet carries more than one candidate.

type MappedField =
  | 'type'
  | 'usage'
  | 'description'
  | 'manufacturer'
  | 'series'
  | 'model'
  | 'partNumber'
  | 'lightSource'
  | 'cct'
  | 'lumens'
  | 'watts'
  | 'control'
  | 'finish'
  | 'qty'
  | 'unitPrice';

const ALIASES: Record<MappedField, string[]> = {
  type: ['type', 'fxttype', 'fixturetype', 'fxtid', 'fixtureid', 'typecode', 'tag', 'id'],
  usage: ['usage', 'fxtusage', 'purpose', 'application', 'location'],
  description: ['description', 'fxtdescription', 'fixturedescription', 'fxtdescriptionshort'],
  manufacturer: ['manufacturer', 'fxtmanufacturer', 'mfr', 'manufacture', 'brand', 'make'],
  series: ['series', 'fxtseries', 'family', 'range'],
  model: ['model', 'fxtmodel', 'modelname', 'modelno'],
  partNumber: [
    'partnumber',
    'pn',
    'fxtpn',
    'partno',
    'catalogno',
    'catalognumber',
    'catalogue',
    'catno',
    'orderingcode',
    'ordercode'
  ],
  lightSource: ['lightsource', 'fxtlightsource', 'source', 'lamp', 'lamptype'],
  cct: ['cct', 'fxtcct', 'colourtemperature', 'colortemperature', 'colourtemp', 'kelvin'],
  lumens: ['lm', 'lumens', 'lumen', 'fxtoutput', 'lumenoutput', 'output', 'fxtlm'],
  watts: ['loadw', 'watt', 'watts', 'fxtwatt', 'w', 'power', 'wattage'],
  control: ['control', 'fxtcontrolprotocol', 'controlprotocol', 'dimming', 'controlmethod'],
  finish: ['finish', 'fxtfinish', 'colourfinish', 'colorfinish'],
  qty: ['qty', 'quantity', 'totalqty', 'count'],
  unitPrice: ['unitprice', 'unitrate', 'rate', 'priceperunit']
};

const DETAIL_FIELDS: MappedField[] = [
  'manufacturer',
  'series',
  'model',
  'partNumber',
  'lightSource',
  'cct',
  'lumens',
  'watts',
  'control',
  'finish'
];

const MAX_HEADER_SCAN_ROWS = 30;
const MAX_IMPORT_ROWS = 5000;
const MIN_HEADER_FIELDS = 3;

export interface ImportResult {
  sheetName: string;
  rows: FixtureRow[];
  // Sheets that look like fixture schedules, best first (for a sheet picker).
  candidates: string[];
  headerRow: number; // 1-based
  mappedHeaders: Partial<Record<MappedField, string>>;
  skipped: { blank: number; section: number; noType: number };
}

export class ScheduleImportError extends Error {}

export function normalizeHeader(h: unknown): string {
  return String(h ?? '')
    .toLowerCase()
    .replace(/[^a-z0-9]/g, '');
}

function asNumeric(v: string | number | null): string | number | null {
  if (typeof v === 'string' && /^\s*-?[\d,]+(\.\d+)?\s*$/.test(v)) {
    const n = toNumber(v);
    if (n !== null) return n;
  }
  return v;
}

interface HeaderMatch {
  row: number;
  columns: Partial<Record<MappedField, number>>;
  names: Partial<Record<MappedField, string>>;
  score: number;
}

function matchHeaderRow(ws: SheetGrid, rowNumber: number): HeaderMatch | null {
  const byNorm = new Map<string, { col: number; name: string }>();
  for (const [col, text] of ws.rowCells(rowNumber)) {
    const norm = normalizeHeader(text);
    if (norm && !byNorm.has(norm)) byNorm.set(norm, { col, name: String(text) });
  }
  const columns: HeaderMatch['columns'] = {};
  const names: HeaderMatch['names'] = {};
  const used = new Set<number>();
  // 'type' claims its column before the weaker 'id' fallback is considered.
  for (const field of Object.keys(ALIASES) as MappedField[]) {
    for (const alias of ALIASES[field]) {
      const hit = byNorm.get(alias);
      if (!hit || used.has(hit.col)) continue;
      if (field === 'type' && alias === 'id' && byNorm.has('type')) continue;
      columns[field] = hit.col;
      names[field] = hit.name;
      used.add(hit.col);
      break;
    }
  }
  const score = Object.keys(columns).length;
  if (columns.type === undefined || score < MIN_HEADER_FIELDS) return null;
  return { row: rowNumber, columns, names, score };
}

function findHeader(ws: SheetGrid): HeaderMatch | null {
  let best: HeaderMatch | null = null;
  const limit = Math.min(ws.rowCount, MAX_HEADER_SCAN_ROWS);
  for (let r = 1; r <= limit; r++) {
    const m = matchHeaderRow(ws, r);
    if (m && (!best || m.score > best.score)) best = m;
  }
  return best;
}

// Prefer sheets named like the fixture type list; push BoQ/collated/control/room sheets down.
function sheetBonus(name: string): number {
  let b = 0;
  if (/type/i.test(name)) b += 2;
  if (/schedule|fixtures/i.test(name)) b += 1;
  if (/boq|collated|room|control|profile|pivot/i.test(name)) b -= 4;
  return b;
}

function extractRows(
  ws: SheetGrid,
  header: HeaderMatch
): { rows: FixtureRow[]; skipped: ImportResult['skipped'] } {
  const rows: FixtureRow[] = [];
  const skipped = { blank: 0, section: 0, noType: 0 };
  const get = (r: number, field: MappedField): string | number | null => {
    const col = header.columns[field];
    return col === undefined ? null : ws.cell(r, col);
  };
  // Only rows that exist are visited; gaps are counted, never iterated.
  const present = ws.rowIndexes.filter(r => r > header.row);
  skipped.blank = Math.max(0, ws.rowCount - header.row - present.length);
  for (const r of present) {
    const type = get(r, 'type');
    if (type === null || String(type).trim() === '') {
      skipped.noType++;
      continue;
    }
    const typeText = String(type).trim();
    const details = DETAIL_FIELDS.filter(f => get(r, f) !== null).length;
    // Section rows ("LD-xx | Downlights") carry only a type code and a heading.
    if (details === 0 || /-x+$/i.test(typeText)) {
      skipped.section++;
      continue;
    }
    const fixture: FixtureRow = { type: typeText };
    for (const field of Object.keys(header.columns) as MappedField[]) {
      if (field === 'type') continue;
      const v = get(r, field);
      if (v === null) continue;
      if (field === 'qty' || field === 'unitPrice') {
        const n = toNumber(v);
        if (n !== null) fixture[field] = n;
      } else if (field === 'lumens' || field === 'watts') {
        fixture[field] = asNumeric(v) as string | number;
      } else {
        fixture[field] = v;
      }
    }
    rows.push(fixture);
    if (rows.length > MAX_IMPORT_ROWS) {
      throw new ScheduleImportError(
        `Sheet "${ws.name}" has more than ${MAX_IMPORT_ROWS} fixture rows; not a lighting schedule.`
      );
    }
  }
  return { rows, skipped };
}

export async function parseScheduleWorkbook(
  data: ArrayBuffer | Uint8Array,
  sheetName?: string
): Promise<ImportResult> {
  let sheets: SheetGrid[];
  try {
    sheets = readWorkbook(data);
  } catch (e) {
    throw new ScheduleImportError(
      `Could not read the file as an .xlsx workbook: ${e instanceof Error ? e.message : String(e)}`
    );
  }
  const found: Array<{ ws: SheetGrid; header: HeaderMatch; rank: number }> = [];
  for (const ws of sheets) {
    if (ws.hidden) continue;
    const header = findHeader(ws);
    if (header) found.push({ ws, header, rank: header.score + sheetBonus(ws.name) });
  }
  if (found.length === 0) {
    throw new ScheduleImportError(
      'No fixture schedule found: no sheet has a header row with a Type column plus at least 2 of ' +
        'Description, Manufacturer, Series, Model, Part number, CCT, Watts.'
    );
  }
  found.sort((a, b) => b.rank - a.rank);
  const chosen = sheetName ? found.find(f => f.ws.name === sheetName) : found[0];
  if (!chosen) throw new ScheduleImportError(`Sheet "${sheetName}" is not a fixture schedule.`);
  const { rows, skipped } = extractRows(chosen.ws, chosen.header);
  if (rows.length === 0) {
    throw new ScheduleImportError(`Sheet "${chosen.ws.name}" has a header but no fixture rows.`);
  }
  return {
    sheetName: chosen.ws.name,
    rows,
    candidates: found.map(f => f.ws.name),
    headerRow: chosen.header.row,
    mappedHeaders: chosen.header.names,
    skipped
  };
}
