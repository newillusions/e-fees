// Fixture schedule model for the Univer grid.
//
// e-fees has no fixture-schedule data model of its own (fixtures live in
// AILX). Rows are a plain typed list, seeded with a sample or filled by
// importing an issued Emittiv lighting-schedule workbook (importXlsx.ts).
//
// Sheet layout (0-based rows):
//   row 0  grand total   (label in col 0, SUM of the line totals in the Line total col)
//   row 1  headers
//   row 2+ fixtures, then SPARE_ROWS pre-formulated rows for typing new fixtures

export type FixtureField =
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
  | 'finish';

export type CellText = string | number;

export interface FixtureRow {
  type: string;
  usage?: CellText;
  description?: CellText;
  manufacturer?: CellText;
  series?: CellText;
  model?: CellText;
  partNumber?: CellText;
  lightSource?: CellText;
  cct?: CellText;
  lumens?: CellText;
  watts?: CellText;
  control?: CellText;
  finish?: CellText;
  // Workbooks do not carry these; the user types them in.
  qty?: number | null;
  unitPrice?: number | null;
}

interface ColumnDef {
  key: FixtureField | 'qty' | 'unitPrice' | 'lineTotal';
  header: string;
  width: number;
}

export const COLUMNS: readonly ColumnDef[] = [
  { key: 'type', header: 'Type', width: 80 },
  { key: 'usage', header: 'Usage', width: 120 },
  { key: 'description', header: 'Description', width: 280 },
  { key: 'manufacturer', header: 'Manufacturer', width: 120 },
  { key: 'series', header: 'Series', width: 110 },
  { key: 'model', header: 'Model', width: 140 },
  { key: 'partNumber', header: 'Part number', width: 200 },
  { key: 'lightSource', header: 'Light source', width: 90 },
  { key: 'cct', header: 'CCT', width: 70 },
  { key: 'lumens', header: 'Lumens', width: 70 },
  { key: 'watts', header: 'Watts', width: 70 },
  { key: 'control', header: 'Control', width: 100 },
  { key: 'finish', header: 'Finish', width: 100 },
  { key: 'qty', header: 'Qty', width: 70 },
  { key: 'unitPrice', header: 'Unit price (AED)', width: 130 },
  { key: 'lineTotal', header: 'Line total (AED)', width: 140 }
];

export const COLUMN_COUNT = COLUMNS.length;
export const QTY_COL = COLUMNS.findIndex(c => c.key === 'qty');
export const PRICE_COL = COLUMNS.findIndex(c => c.key === 'unitPrice');
export const TOTAL_COL = COLUMNS.findIndex(c => c.key === 'lineTotal');
export const HEADER_ROW = 1;
export const FIRST_DATA_ROW = 2;
export const SPARE_ROWS = 50;

export const SAMPLE_FIXTURES: FixtureRow[] = [
  {
    type: 'L1',
    description: 'Recessed downlight, 3000K, 10W',
    cct: '3000K',
    watts: 10,
    qty: 120,
    unitPrice: 48.5
  },
  {
    type: 'L2',
    description: 'Linear LED profile, 4000K, 14W/m',
    cct: '4000K',
    watts: 14,
    qty: 64,
    unitPrice: 112
  },
  { type: 'L3', description: 'Pendant, opal glass, 3000K', cct: '3000K', qty: 12, unitPrice: 640 },
  { type: 'L4', description: 'Wall washer, 24V, 8W', watts: 8, qty: 36, unitPrice: 96.25 },
  { type: 'L5', description: 'Exterior bollard, IP66', qty: 18, unitPrice: 385 }
];

// One grid cell: a constant value, or a formula with its cached result.
export interface GridCell {
  v?: string | number | null;
  f?: string;
}

export function colLetter(index: number): string {
  let n = index + 1;
  let s = '';
  while (n > 0) {
    const r = (n - 1) % 26;
    s = String.fromCharCode(65 + r) + s;
    n = Math.floor((n - 1) / 26);
  }
  return s;
}

const isBlank = (v: unknown): boolean => v === undefined || v === null || v === '';

export function toNumber(v: unknown): number | null {
  if (typeof v === 'number') return Number.isFinite(v) ? v : null;
  if (typeof v === 'string' && v.trim() !== '') {
    const n = Number(v.replace(/,/g, ''));
    return Number.isFinite(n) ? n : null;
  }
  return null;
}

// Line total formula for a 1-based sheet row; blank when both inputs are blank.
export function lineTotalFormula(sheetRow: number): string {
  const q = `${colLetter(QTY_COL)}${sheetRow}`;
  const p = `${colLetter(PRICE_COL)}${sheetRow}`;
  return `=IF(AND(${q}="",${p}=""),"",${q}*${p})`;
}

export function grandTotalFormula(lastSheetRow: number): string {
  const c = colLetter(TOTAL_COL);
  return `=SUM(${c}${FIRST_DATA_ROW + 1}:${c}${lastSheetRow})`;
}

function lineTotalValue(qty: unknown, price: unknown): number | string {
  if (isBlank(qty) && isBlank(price)) return '';
  return (toNumber(qty) ?? 0) * (toNumber(price) ?? 0);
}

function sumNumbers(values: unknown[]): number {
  return values.reduce<number>((s, v) => s + (typeof v === 'number' ? v : 0), 0);
}

// Build the sheet as a 2D cell matrix: grand total row, header row, fixtures, spare rows.
export function buildCellMatrix(rows: FixtureRow[], spare = SPARE_ROWS): GridCell[][] {
  const total = rows.length + spare;
  const lastSheetRow = FIRST_DATA_ROW + total;

  const lineValues: Array<number | string> = [];
  const body: GridCell[][] = [];
  for (let i = 0; i < total; i++) {
    const r = rows[i];
    const sheetRow = FIRST_DATA_ROW + i + 1;
    const line: GridCell[] = COLUMNS.map(col => {
      if (!r || col.key === 'lineTotal') return {};
      const v = r[col.key];
      return isBlank(v) ? {} : { v: v as CellText };
    });
    const lt = lineTotalValue(r?.qty, r?.unitPrice);
    lineValues.push(lt);
    line[TOTAL_COL] = { f: lineTotalFormula(sheetRow), v: lt };
    body.push(line);
  }

  const grand: GridCell[] = COLUMNS.map(() => ({}));
  grand[0] = { v: 'Grand total' };
  grand[TOTAL_COL] = { f: grandTotalFormula(lastSheetRow), v: sumNumbers(lineValues) };
  return [grand, COLUMNS.map(c => ({ v: c.header })), ...body];
}

type SnapCell = { v?: string | number; f?: string; t?: number; s?: string };

// Convert the matrix to a Univer workbook snapshot (IWorkbookData shape).
export function buildSnapshot(rows: FixtureRow[], id = 'fixture-schedule') {
  const matrix = buildCellMatrix(rows);
  const cellData: Record<number, Record<number, SnapCell>> = {};
  matrix.forEach((row, r) => {
    cellData[r] = {};
    row.forEach((cell, c) => {
      if (cell.v === undefined && cell.f === undefined) return;
      const out: SnapCell = {};
      if (cell.f) out.f = cell.f;
      if (cell.v !== undefined && cell.v !== null) {
        out.v = cell.v;
        out.t = typeof cell.v === 'number' ? 2 : 1;
      }
      if (r === 0 || r === HEADER_ROW) out.s = 'bold';
      cellData[r][c] = out;
    });
  });
  const columnData: Record<number, { w: number }> = {};
  COLUMNS.forEach((c, i) => (columnData[i] = { w: c.width }));
  return {
    id,
    name: 'Fixture schedule',
    appVersion: '1.0.0',
    locale: 'enUS',
    styles: { bold: { bl: 1 } },
    sheetOrder: ['sheet1'],
    sheets: {
      sheet1: {
        id: 'sheet1',
        name: 'Fixtures',
        rowCount: matrix.length + 20,
        columnCount: COLUMN_COUNT + 2,
        columnData,
        cellData
      }
    }
  };
}

// Turn whatever the grid currently holds into the matrix that gets exported.
// - keeps EVERY row up to the last one with content (rows the user added included)
//   and every column the grid holds (columns the user added included);
// - drops the trailing spare rows that only carry the pre-filled line-total formula;
// - rebuilds the grand total over exactly the exported rows.
export function finalizeForExport(raw: GridCell[][]): GridCell[][] {
  const width = Math.max(COLUMN_COUNT, ...raw.map(r => r.length));
  const pad = (r: GridCell[] | undefined): GridCell[] =>
    Array.from({ length: width }, (_, c) => ({ ...(r?.[c] ?? {}) }));

  const hasContent = (row: GridCell[]) =>
    row.some((cell, c) => c !== TOTAL_COL && !cell.f && !isBlank(cell.v));

  let last = HEADER_ROW;
  for (let r = FIRST_DATA_ROW; r < raw.length; r++) {
    if (hasContent(pad(raw[r]))) last = r;
  }

  const out: GridCell[][] = [pad(raw[0]), pad(raw[HEADER_ROW])];
  const lineValues: unknown[] = [];
  for (let r = FIRST_DATA_ROW; r <= last; r++) {
    const row = pad(raw[r]);
    const existing = row[TOTAL_COL];
    const computed = lineTotalValue(row[QTY_COL].v, row[PRICE_COL].v);
    row[TOTAL_COL] = {
      f: existing.f ?? lineTotalFormula(r + 1),
      v: isBlank(existing.v) ? computed : existing.v
    };
    lineValues.push(toNumber(row[TOTAL_COL].v));
    out.push(row);
  }
  const grand = out[0];
  if (isBlank(grand[0].v)) grand[0] = { v: 'Grand total' };
  grand[TOTAL_COL] = { f: grandTotalFormula(last + 1), v: sumNumbers(lineValues) };
  return out;
}

// True when the grid differs from what was loaded into it (typed Qty/Unit price,
// edited text, added rows or columns). Used to ask before a re-import discards work.
export function hasUserEdits(raw: GridCell[][], loaded: FixtureRow[]): boolean {
  const expected = buildCellMatrix(loaded);
  const norm = (c: GridCell | undefined): string =>
    isBlank(c?.v) ? '' : typeof c!.v === 'number' ? String(c!.v) : String(c!.v).trim();
  for (let r = HEADER_ROW; r < Math.max(raw.length, expected.length); r++) {
    const width = Math.max(raw[r]?.length ?? 0, expected[r]?.length ?? 0, COLUMN_COUNT);
    for (let c = 0; c < width; c++) {
      if (r >= FIRST_DATA_ROW && c === TOTAL_COL) continue; // computed, not typed
      if (norm(raw[r]?.[c]) !== norm(expected[r]?.[c])) return true;
    }
  }
  return false;
}
