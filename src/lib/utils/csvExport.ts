import type { Fee } from '../../types/database';

export const FEES_CSV_HEADER = [
  'Number',
  'Project',
  'Company',
  'Status',
  'Issue Date',
  'Currency',
  'Quoted Fee'
] as const;

export interface FeesCsvLookups {
  getProjectName: (projectRef: Fee['project_id']) => string;
  getCompanyName: (companyRef: Fee['company_id']) => string;
}

/** Quote a CSV field (RFC 4180); also neutralises spreadsheet formula injection. */
export function escapeCsvField(value: string): string {
  let v = value;
  if (/^[=+\-@\t\r]/.test(v)) v = `'${v}`;
  return /[",\r\n]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v;
}

/**
 * Build a CSV (CRLF rows, no BOM) from the given fee rows, in the given order.
 * Currency is the quote currency (falling back to the base currency); quoted
 * fee is left empty when the fee has no pricing.
 */
export function buildFeesCsv(fees: Fee[], lookups: FeesCsvLookups): string {
  const rows: string[][] = [[...FEES_CSV_HEADER]];
  for (const fee of fees) {
    const config = fee.pricing?.config;
    const quoted = config?.quoted_fee;
    rows.push([
      fee.number ?? '',
      lookups.getProjectName(fee.project_id) ?? '',
      lookups.getCompanyName(fee.company_id) ?? '',
      fee.status ?? '',
      fee.issue_date ?? '',
      config ? config.quote_currency || config.currency || '' : '',
      typeof quoted === 'number' && Number.isFinite(quoted) ? String(quoted) : ''
    ]);
  }
  return rows.map(r => r.map(escapeCsvField).join(',')).join('\r\n') + '\r\n';
}
