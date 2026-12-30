import { useEffect, useRef } from 'react';
import { Button, SidePanel } from '@canvas/design';
import { ICON_SIZE, Info, TriangleAlert } from '@canvas/design/icons';
import { COLORS, type Finding, type FoundPlace, type Severity } from './check';
import { CitedText } from './CitedText';
import type { Check } from './useCheck';
import type { SheetInfo } from './workbook';

/** How many places of one finding are links. */
const PLACES = 6;
const GROUPS: readonly [Severity, string][] = [
  ['error', 'Errors'],
  ['warning', 'Warnings'],
  ['note', 'Notes'],
];

export interface CheckPanelProps {
  id: string;
  /** Another panel is in front of it. */
  hidden: boolean;
  /** Null while the workbook is checked for the first time. */
  check: Check | null;
  sheets: readonly SheetInfo[];
  onShowCells: (address: string) => boolean;
  /** Gives cells the look of an input, which also offers them in What if. */
  onMarkInputs: (places: readonly FoundPlace[]) => void;
  onClose: () => void;
}

/** What an audit finds in the workbook, each with its cells. */
export function CheckPanel(props: CheckPanelProps) {
  const { id, hidden, check, sheets, onShowCells, onMarkInputs, onClose } = props;
  const panel = useRef<HTMLDivElement>(null);
  useEffect(() => panel.current?.focus({ preventScroll: true }), []);
  const show = (address: string, of: Finding) => {
    // Rows may just have moved. The panel then shows where the finding is now.
    if (check?.old && !check.waits && !check.again().some((now) => same(now, of))) return;
    if (!onShowCells(address)) return;
    // Where the panel lies over the sheet, it would cover them.
    if (panel.current && getComputedStyle(panel.current).position === 'absolute') onClose();
  };
  const mark = (of: Finding) => {
    // Cells may have moved since the check, as above.
    const now = check?.old ? check.again().find((found) => same(found, of)) : of;
    if (!now) return;
    onMarkInputs(now.places);
    check?.again();
    // The row with the button goes away.
    panel.current?.focus({ preventScroll: true });
  };
  const { findings = [], more = 0, problem, notCalculated, waits } = check ?? {};
  return (
    <SidePanel
      id={id}
      ref={panel}
      tabIndex={-1}
      mode="panel"
      open={!hidden}
      title="Check"
      className="sc-explain sc-check"
      onClose={onClose}
    >
      <p role="status">{check ? summary(findings.length + more, problem) : 'Checking'}</p>
      {notCalculated && <p>{notCalculated}</p>}
      {waits && (
        <div className="sc-check-old">
          <p>The workbook changed since this check, so some of it may be out of date.</p>
          <Button
            size="sm"
            onClick={() => {
              check?.again();
              // This button goes away, and the focus would go with it.
              panel.current?.focus({ preventScroll: true });
            }}
          >
            Check again
          </Button>
        </div>
      )}
      {GROUPS.map(([severity, title]) => {
        const all = findings.filter((finding) => finding.severity === severity);
        return (
          all.length > 0 && (
            <section key={severity}>
              <h3>{`${title} (${all.length.toLocaleString()})`}</h3>
              <ul>
                {all.map((finding) => (
                  <Row
                    key={`${finding.rule} ${finding.places[0]?.address} ${finding.message}`}
                    {...{ finding, sheets, show, mark }}
                  />
                ))}
              </ul>
            </section>
          )
        );
      })}
      {more > 0 && <p>{`${more.toLocaleString()} more are not listed.`}</p>}
    </SidePanel>
  );
}

const same = (a: Finding, b: Finding): boolean =>
  a.rule === b.rule &&
  a.message === b.message &&
  a.places.map((p) => p.address).join() === b.places.map((p) => p.address).join();

function summary(count: number, problem?: string): string {
  if (problem) return problem;
  if (!count) return 'Nothing was found.';
  return count === 1 ? 'One thing to look at.' : `${count.toLocaleString()} things to look at.`;
}

function Row({
  finding,
  sheets,
  show,
  mark,
}: {
  finding: Finding;
  sheets: readonly SheetInfo[];
  show: (address: string, of: Finding) => void;
  mark: (of: Finding) => void;
}) {
  const { severity, message, detail, places } = finding;
  const Icon = severity === 'note' ? Info : TriangleAlert;
  const rest = places.length - PLACES + (finding.more ?? 0);
  return (
    <li>
      <Icon size={ICON_SIZE.md} color={COLORS[severity]} aria-hidden="true" />
      <div>
        <p>
          <CitedText
            text={message}
            sheets={sheets}
            here={places[0]?.sheet}
            onShowCells={(address) => show(address, finding)}
          />
        </p>
        {detail && <p>{detail}</p>}
        <div className="sc-check-places">
          {places.slice(0, PLACES).map(({ address }) => (
            <button
              key={address}
              type="button"
              className="sc-link"
              onClick={() => show(address, finding)}
            >
              {address}
            </button>
          ))}
          {rest > 0 && <span>{`and ${rest.toLocaleString()} more`}</span>}
        </div>
        {finding.rule === 'input-not-styled' && (
          <Button size="sm" onClick={() => mark(finding)}>
            {places.length > 1 ? 'Mark as inputs' : 'Mark as an input'}
          </Button>
        )}
      </div>
    </li>
  );
}
