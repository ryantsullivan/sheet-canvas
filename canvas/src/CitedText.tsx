import { partsOf } from './cited';
import { inSheet } from './links';
import type { SheetInfo } from './workbook';

/** A text whose cells are links to them. An address without a sheet means one on `here`. */
export function CitedText({
  text,
  sheets,
  here,
  formula,
  onShowCells,
}: {
  text: string;
  sheets: readonly SheetInfo[];
  /** The id of the sheet that the text is about. */
  here?: string | undefined;
  /** Whether it is a formula, where Q1 is a cell and not a quarter. */
  formula?: boolean;
  onShowCells: (address: string) => void;
}) {
  return partsOf(text, sheets, here, formula).map(({ text, place }, at) => {
    if (!place) return text;
    const sheet = sheets.find((s) => s.id === place.sheet)!;
    const cells = text.slice(text.lastIndexOf('!') + 1);
    return (
      <button
        key={at}
        type="button"
        className="sc-link sc-cited"
        onClick={(e) => {
          // A card that the text is on goes to its own cells when it is clicked.
          e.stopPropagation();
          onShowCells(inSheet(sheet.name, cells));
        }}
      >
        {text}
      </button>
    );
  });
}
