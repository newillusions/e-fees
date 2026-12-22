// Univer wiring. This module (and everything it imports) must only be
// loaded via dynamic import() so the Univer bundle stays in its own chunk.
import { createUniver, LocaleType, mergeLocales } from '@univerjs/presets';
import { UniverSheetsCorePreset } from '@univerjs/preset-sheets-core';
import SheetsCoreEnUS from '@univerjs/preset-sheets-core/locales/en-US';
import '@univerjs/preset-sheets-core/lib/index.css';
import { buildSnapshot, type FixtureRow, type GridCell } from './model';

export interface MountedGrid {
  // Read the current sheet (formula text + cached values) as a cell matrix.
  readMatrix(): GridCell[][];
  dispose(): void;
}

export function mountFixtureGrid(container: HTMLElement, rows: FixtureRow[]): MountedGrid {
  const { univerAPI, univer } = createUniver({
    locale: LocaleType.EN_US,
    locales: { [LocaleType.EN_US]: mergeLocales(SheetsCoreEnUS) },
    presets: [UniverSheetsCorePreset({ container, header: false, footer: false })]
  });
  const snapshot = buildSnapshot(rows);
  const wb = univerAPI.createWorkbook(snapshot as never);
  const mounted: MountedGrid = {
    readMatrix() {
      // Everything the sheet holds: rows and columns the user added included.
      const range = wb.getActiveSheet().getDataRange();
      const values = range.getValues();
      const formulas = range.getFormulas();
      return values.map((line, r) =>
        line.map((v, c) => {
          const cell: GridCell = {};
          const f = formulas[r]?.[c];
          if (f) cell.f = f;
          if (v !== null && v !== undefined && v !== '') cell.v = v as string | number;
          return cell;
        })
      );
    },
    dispose() {
      univer.dispose();
    }
  };
  // Dev-only handle so in-app tests (Tauri MCP execute_js) can type into cells and
  // read the sheet back. Dead-code eliminated from production builds.
  if (import.meta.env.DEV) {
    Object.assign(window, { __fixtureGridApi: univerAPI, __fixtureGrid: mounted });
  }
  return mounted;
}
