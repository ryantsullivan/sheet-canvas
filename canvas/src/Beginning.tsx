import { useEffect, useRef, useState } from 'react';
import { FirstSteps, offer, AI_COMMANDS, THE_AI_FIRST } from '@canvas/design';
import { ChevronRight, FileText, ICON_SIZE, Sparkles, Table } from '@canvas/design/icons';
import { useSheetVersion, type GridController, type SheetEdit } from '@sheet-canvas/grid';
import { DraftForm } from './DraftForm';
import { importFile, opens } from './live/books';
import type { WorkbookSource } from './workbook';

const row = (at: number, ...inputs: string[]) =>
  inputs.map((input, i) => ({ row: at, col: i + 1, input }));

/** A small budget with its formulas, to type over. */
const BUDGET: SheetEdit[] = [
  {
    type: 'set',
    cells: [
      ...row(1, 'Item', 'Planned', 'Actual', 'Difference'),
      ...row(2, 'Rent', '1200', '1200', '=C2-B2'),
      ...row(3, 'Food', '450', '480', '=C3-B3'),
      ...row(4, 'Travel', '150', '120', '=C4-B4'),
      ...row(5, 'Total', '=SUM(B2:B4)', '=SUM(C2:C4)', '=C5-B5'),
    ],
  },
  { type: 'look', ranges: [{ top: 1, left: 1, bottom: 1, right: 4 }], role: 'header' },
  { type: 'look', ranges: [{ top: 2, left: 2, bottom: 4, right: 3 }], role: 'input' },
  { type: 'look', ranges: [{ top: 5, left: 1, bottom: 5, right: 4 }], role: 'total' },
  { type: 'look', ranges: [{ top: 2, left: 2, bottom: 5, right: 4 }], format: 'integer' },
];

/** The ways to begin in a workbook that has nothing in it yet. It leaves once there is something. */
export function Beginning({
  workbook,
  grid,
  say,
  onFailed,
}: {
  workbook: WorkbookSource;
  grid: GridController;
  say: (words: string) => void;
  onFailed: (why: string) => void;
}) {
  const chooser = useRef<HTMLInputElement>(null);
  useSheetVersion(grid.sheet);
  const { words } = workbook;
  const [closed, setClosed] = useState(!!words?.get('begun'));
  const [asks, setAsks] = useState(false);
  useEffect(() => {
    if (!grid.sheet.used()) workbook.expectDraft?.();
  }, [workbook, grid]);
  // Something can be on the sheet by now, and the words are still the person's.
  if (asks && words && workbook.askForDraft)
    return (
      <DraftForm
        words={words}
        isEmpty={() => !grid.sheet.used() && !grid.sheet.floats?.().length}
        onSend={(ask, say) => workbook.askForDraft!(ask, say)}
        onClose={(asked) => {
          setAsks(false);
          if (asked) {
            setClosed(true);
            say(`${THE_AI_FIRST} is asked. You can type meanwhile, and it works around that.`);
          }
          grid.takeFocus();
        }}
      />
    );
  if (closed || grid.sheet.used() || grid.sheet.floats?.().length) return null;
  const icon = { size: 16, 'aria-hidden': true } as const;
  const bring = async (file: File | undefined) => {
    if (!file) return;
    say(`Reading ${file.name}`);
    try {
      location.assign(opens((await importFile(file)).path));
    } catch (why) {
      onFailed(why instanceof Error ? why.message : String(why));
    }
  };
  return (
    <>
      <input
        ref={chooser}
        type="file"
        hidden
        aria-label="Excel file"
        accept=".xlsx,.xlsm"
        onChange={(e) => void bring(e.currentTarget.files?.[0])}
      />
      <FirstSteps
        title="Type anywhere to begin, or:"
        commands={[
          ...(workbook.askForDraft && words
            ? [
                offer('ask', `${AI_COMMANDS.ask} to build it`, () => setAsks(true), {
                  icon: <Sparkles {...icon} />,
                }),
              ]
            : []),
          offer(
            'budget',
            'Start with a small budget',
            () => {
              grid.apply(BUDGET);
              grid.takeFocus();
              say('A budget is on the sheet. Type over what differs.');
            },
            { icon: <Table {...icon} /> },
          ),
          offer('excel', 'Open an Excel file', () => chooser.current?.click(), {
            icon: <FileText {...icon} />,
          }),
        ]}
        onClose={() => {
          words?.set('begun', true);
          setClosed(true);
          grid.takeFocus();
        }}
      />
    </>
  );
}

/** What an Excel file had that this workbook has not. */
export function LeftBehind({ notes, onClose }: { notes: readonly string[]; onClose: () => void }) {
  return (
    <FirstSteps
      title={`${notes.length === 1 ? 'One thing' : `${notes.length} things`} from the Excel file came along differently, or not at all.`}
      commands={[]}
      onClose={onClose}
    >
      <details className="sc-left-behind">
        <summary>
          <ChevronRight size={ICON_SIZE.sm} aria-hidden="true" />
          Show them
        </summary>
        <ul>
          {notes.map((note) => (
            <li key={note}>{note}</li>
          ))}
        </ul>
      </details>
    </FirstSteps>
  );
}
