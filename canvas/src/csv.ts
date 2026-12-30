import type { SheetSource } from '@sheet-canvas/grid';

const quoted = (text: string) => (/[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text);

/** A sheet as CSV, each cell as it shows, from A1 to the last one that holds something, as Excel saves it. */
export function csvOf(sheet: Pick<SheetSource, 'used' | 'cell'>): string {
  const { bottom, right } = sheet.used() ?? { bottom: 0, right: 0 };
  let out = '';
  for (let row = 1; row <= bottom; row++) {
    const line: string[] = [];
    for (let col = 1; col <= right; col++) line.push(quoted(sheet.cell(row, col)?.text ?? ''));
    out += `${line.join(',')}\r\n`;
  }
  return out;
}

/** Saves it to the person's computer. The mark at the start tells Excel that it is Unicode. */
export function saveCsv(sheet: SheetSource): void {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(new Blob(['\ufeff', csvOf(sheet)], { type: 'text/csv' }));
  link.download = `${sheet.name.replace(/[<>:"/\\|?*]/g, '-')}.csv`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
}
