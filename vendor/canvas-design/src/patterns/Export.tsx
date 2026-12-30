import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { Button, IconButton } from '../components/Button';
import { typesIn } from '../commands';
import { X } from '../icons';

/** A thing to look at before a file is shared. */
export interface ExportLook {
  /** What the engine says of it. What stands between backticks is set apart. */
  words: string;
  /** The way there, such as "Go to slide 3". */
  go?: { label: string; run: () => void };
}

export interface ExportedFile {
  /** Where the engine keeps it in the project, such as `build/plan.xlsx`. */
  file: string;
  content: Blob;
  looks: ExportLook[];
}

/** `what` is the kind of file, as it reads in a sentence: "Excel file", "PDF". */
export type ExportPhase =
  | { at: 'working'; what: string }
  | { at: 'done'; what: string; made: ExportedFile }
  | { at: 'failed'; what: string; why: string };

export interface Exporting {
  phase: ExportPhase | null;
  /** Makes a file and gives it to the browser. While one is being made, another is not begun. */
  start: (what: string, make: (stop: AbortSignal) => Promise<ExportedFile>) => void;
  /** Puts the card away, and stops waiting for a file that is still being made. */
  close: () => void;
}

/** Gives the browser a file to keep. */
function download({ file, content }: ExportedFile) {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(content);
  link.download = file.split('/').at(-1)!;
  link.click();
  // The browser reads it after this turn.
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
}

/**
 * Takes apart what an engine answers to an export: a line of JSON that says what became of it, and
 * after it the file.
 */
export async function readExport<T>(answer: Blob): Promise<[T, Blob]> {
  const bytes = new Uint8Array(await answer.arrayBuffer());
  const end = bytes.indexOf(10);
  const said = JSON.parse(new TextDecoder().decode(bytes.subarray(0, end))) as T;
  return [said, answer.slice(end + 1)];
}

/** Exports from the page, one at a time. `ExportCard` shows what became of them. */
export function useExport(): Exporting {
  const [phase, setPhase] = useState<ExportPhase | null>(null);
  const making = useRef<AbortController | null>(null);
  useEffect(
    () => () => {
      making.current?.abort();
      making.current = null;
    },
    [],
  );
  const start = useCallback<Exporting['start']>((what, make) => {
    if (making.current) return;
    const mine = new AbortController();
    making.current = mine;
    setPhase({ at: 'working', what });
    void (async () => {
      let next: ExportPhase;
      try {
        next = { at: 'done', what, made: await make(mine.signal) };
      } catch (e) {
        next = { at: 'failed', what, why: e instanceof Error ? e.message : String(e) };
      }
      if (mine.signal.aborted) return;
      making.current = null;
      setPhase(next);
      if (next.at === 'done') download(next.made);
    })();
  }, []);
  const close = useCallback(() => {
    making.current?.abort();
    making.current = null;
    setPhase(null);
  }, []);
  return { phase, start, close };
}

const said = (words: string): ReactNode =>
  words.split('`').map((part, i) => (i % 2 ? <code key={i}>{part}</code> : part));

/** What Escape closes before the card. */
const FIRST =
  ':is([role="menu"], [role="dialog"], [role="alertdialog"])[data-state="open"], .dc-side-panel[data-over]';

const headline = (phase: ExportPhase) =>
  ({
    working: `Exporting the ${phase.what}.`,
    done: `The ${phase.what} is ready.`,
    failed: `The ${phase.what} was not exported.`,
  })[phase.at];

/**
 * What became of the last export, over the foot of the content: where the file is, and what to look at
 * before it is shared. Escape puts it away, wherever the keys are, unless something there has a use for it:
 * a canvas prevents the default of an Escape that did something, and only then. Keep it on the page while there is none too, so that a screen reader hears it.
 */
export function ExportCard({
  phase,
  onClose,
  onLost,
  folded,
  onUnfold,
}: {
  phase: ExportPhase | null;
  onClose: () => void;
  /** Gives the keyboard to the content, when the place the export was asked from is gone. */
  onLost: () => void;
  /** Only its first line, while the person goes on with the content. */
  folded?: boolean;
  onUnfold?: () => void;
}) {
  const card = useRef<HTMLElement>(null);
  const from = useRef<Element | null>(null);
  const working = phase?.at === 'working';
  const failed = phase?.at === 'failed';
  useEffect(() => {
    // The card's own buttons go with it, so they are no place to come back to.
    const at = document.activeElement;
    if (working && !card.current?.contains(at)) from.current = at;
  }, [working]);
  // An export that did not happen needs reading, unless the person has gone on to something else.
  useEffect(() => {
    const at = document.activeElement;
    const still = at === from.current || at === document.body || card.current?.contains(at);
    if (failed && still) card.current?.focus();
  }, [failed]);
  const looks = phase?.at === 'done' ? phase.made.looks : [];
  const close = () => {
    const within = card.current?.contains(document.activeElement);
    onClose();
    if (!within) return;
    const back = from.current;
    if (back instanceof HTMLElement && back.isConnected && back !== document.body) back.focus();
    else onLost();
  };
  const latest = useRef(close);
  latest.current = close;
  // One that is still being made is only stopped from the card itself.
  const settled = !!phase && !working;
  useEffect(() => {
    if (!settled) return;
    // Asked before anything closes by the key, as each press closes one thing.
    let mine = false;
    const before = (e: KeyboardEvent) => {
      const at = e.target;
      mine =
        e.key === 'Escape' &&
        !e.repeat &&
        !e.isComposing &&
        e.keyCode !== 229 &&
        at instanceof Element &&
        !typesIn(at) &&
        !document.querySelector(FIRST);
    };
    const after = (e: KeyboardEvent) => {
      // The canvas can have listeners on the window too, that come after this one.
      if (mine) setTimeout(() => !e.defaultPrevented && latest.current());
    };
    addEventListener('keydown', before, true);
    addEventListener('keydown', after);
    return () => {
      removeEventListener('keydown', before, true);
      removeEventListener('keydown', after);
    };
  }, [settled]);
  return (
    <>
      <p className="dc-sr-only" role="status" aria-label="Export">
        {phase && headline(phase)}
        {phase?.at === 'failed' && ` ${phase.why.replaceAll('`', '')}`}
        {looks.length > 0 && ` ${looks.length} to look at before you share it.`}
      </p>
      {phase && (
        <section
          ref={card}
          className="dc-export"
          aria-label="Export"
          aria-busy={working}
          data-folded={folded || undefined}
          tabIndex={-1}
          onKeyDown={(e) => {
            if (e.key !== 'Escape') return;
            e.stopPropagation();
            close();
          }}
        >
          <header>
            <h2>{headline(phase)}</h2>
            {folded && looks.length > 0 && (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  onUnfold?.();
                  card.current?.focus();
                }}
              >
                {`${looks.length} to look at`}
              </Button>
            )}
            <IconButton size="sm" label={working ? 'Stop the export' : 'Close'} onClick={close}>
              <X size={16} aria-hidden="true" />
            </IconButton>
          </header>
          {phase.at === 'failed' && <p>{said(phase.why)}</p>}
          {phase.at === 'done' && !folded && (
            <>
              <p>
                Downloaded, and kept in the project as <code>{phase.made.file}</code>.{' '}
                <Button size="sm" variant="ghost" onClick={() => download(phase.made)}>
                  Download again
                </Button>
              </p>
              {looks.length > 0 && (
                <>
                  <h3>Before you share it</h3>
                  <ul>
                    {looks.map(({ words, go }, i) => (
                      <li key={i}>
                        {said(words)}{' '}
                        {go && (
                          <Button size="sm" variant="ghost" onClick={go.run}>
                            {go.label}
                          </Button>
                        )}
                      </li>
                    ))}
                  </ul>
                </>
              )}
            </>
          )}
        </section>
      )}
    </>
  );
}
