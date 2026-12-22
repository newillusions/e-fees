import ExcelJS from 'exceljs';
import { COLUMNS, HEADER_ROW, TOTAL_COL, finalizeForExport, type GridCell } from './model';

// Build a NEW xlsx workbook through exceljs (MIT) from the grid contents.
// `raw` is whatever the grid holds (see univerGrid.readMatrix); it is run
// through finalizeForExport so every row and column the user has is written,
// spare rows are dropped and the grand total covers exactly the exported rows.
// Formula cells are written as formulas (with their cached result), never
// flattened to values. Never opens or overwrites an existing file; the
// caller receives bytes and decides where they go.
export async function buildXlsxBuffer(
  raw: GridCell[][],
  sheetName = 'Fixtures'
): Promise<ArrayBuffer> {
  const matrix = finalizeForExport(raw);
  const wb = new ExcelJS.Workbook();
  const ws = wb.addWorksheet(sheetName);
  matrix.forEach((row, r) => {
    row.forEach((cell, c) => {
      if (cell.v === undefined && cell.f === undefined) return;
      if (cell.f === undefined && (cell.v === null || cell.v === '')) return;
      const target = ws.getCell(r + 1, c + 1);
      if (cell.f) {
        const result =
          typeof cell.v === 'number' || typeof cell.v === 'string' ? cell.v : undefined;
        target.value = { formula: cell.f.replace(/^=/, ''), result };
      } else {
        target.value = cell.v ?? null;
      }
    });
  });
  ws.getRow(1).font = { bold: true };
  ws.getRow(HEADER_ROW + 1).font = { bold: true };
  const width = matrix[0].length;
  for (let c = 0; c < width; c++) {
    ws.getColumn(c + 1).width = Math.round((COLUMNS[c]?.width ?? 100) / 7);
  }
  ws.getColumn(TOTAL_COL + 1).numFmt = '#,##0.00';
  ws.views = [{ state: 'frozen', ySplit: HEADER_ROW + 1 }];
  return (await wb.xlsx.writeBuffer()) as ArrayBuffer;
}

export function suggestFilename(date = new Date()): string {
  return `fixture-schedule-${date.toISOString().slice(0, 10)}.xlsx`;
}

function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export type SaveOutcome =
  | { saved: true; where: string }
  | { saved: false; reason: 'cancelled' }
  | { saved: false; reason: 'download-started' };

// Save a freshly built buffer as a new file. In the desktop app the Rust command
// save_fixture_xlsx opens the native save dialog itself and writes only to the
// path the dialog returns; this code sends bytes and a suggested name, never a
// path. The command checks the ZIP signature and the .xlsx extension and refuses
// to overwrite. Success is reported only after the write returned.
// In a plain browser (dev only) it falls back to a download.
export async function saveXlsx(buffer: ArrayBuffer, filename: string): Promise<SaveOutcome> {
  if (isTauri()) {
    const { invoke } = await import('@tauri-apps/api/core');
    const saved = await invoke<string | null>('save_fixture_xlsx', {
      data: Array.from(new Uint8Array(buffer)),
      suggestedName: filename
    });
    return saved ? { saved: true, where: saved } : { saved: false, reason: 'cancelled' };
  }
  const blob = new Blob([buffer], {
    type: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'
  });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
  return { saved: false, reason: 'download-started' };
}
