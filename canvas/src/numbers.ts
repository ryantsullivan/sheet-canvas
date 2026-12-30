// Numbers as people type them in fields beside the sheet, by the same rules as in a cell.

/** Whether the person writes one and a half as `1,5`. */
export const DECIMAL_COMMA = (1.5).toLocaleString().includes(',');

const GROUPED = /^[-+]?\d{1,3}(,\d{3})+(\.\d*)?$/;

/** `NaN` for what is no number. Commas only stand between thousands, or before decimals where that is usual. */
export function readNumber(text: string, decimalComma = DECIMAL_COMMA): number {
  const read = (plain: string) =>
    Number((GROUPED.test(plain) ? plain.replace(/,/g, '') : plain) || NaN);
  const plain = text.replace(/\s/g, '');
  const number = read(plain);
  if (!decimalComma || !Number.isNaN(number)) return number;
  return read(plain.replace(/[.,]/g, (mark) => (mark === ',' ? '.' : ',')));
}
