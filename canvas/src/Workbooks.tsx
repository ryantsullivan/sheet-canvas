import { useCallback, useEffect, useMemo, useRef, useState, type DragEvent } from 'react';
import { Button, FilesHome, TooltipProvider, type HomeFile, THE_AI } from '@canvas/design';
import { useTheme } from '@sheet-canvas/dashboard';
import { importFile, inFiles, list, mistake, opens, repair, type Listed } from './live/books';
import { ago, many } from './review/words';
import { useSlow } from './useSlow';

/** How often the list is read again, since Claude makes workbooks too. */
const AGAIN = 4_000;

const file =
  (dark: boolean) =>
  ({ path, name, problem, detail, sheets, changed, picture }: Listed): HomeFile => ({
    path,
    title: name || path.replace(/^.*\/|\.sheet$/g, ''),
    about: [
      ...(sheets ? [many(sheets, 'sheet')] : []),
      ...(changed ? [`changed ${ago(new Date(changed).toISOString())}`] : []),
    ].join(', '),
    href: opens(path),
    ...(picture && {
      picture: `/api/sheet/picture?${new URLSearchParams({ path, at: String(changed), ...(dark && { dark: '1' }) })}`,
    }),
    ...(problem && {
      problem: mistake(problem),
      ask: repair({ path, problem, ...(detail && { detail }) }),
    }),
  });

const isExcel = (name: string) => /\.xls[xm]$/i.test(name);

/** Why a file is not opened, and what to do instead. */
function refusal(name: string): string {
  if (/\.(xls|xlsb)$/i.test(name))
    return `${name} is in another format of Excel. Open it in Excel, save it as an Excel workbook (.xlsx), and choose that.`;
  if (/\.(csv|tsv|txt|parquet)$/i.test(name))
    return `${name} has data and no workbook. Put it in your project and ask ${THE_AI} to open it, or copy its rows into a new workbook.`;
  return `${name} is not an Excel file. Choose one that ends in .xlsx or .xlsm.`;
}

/** Every workbook of the project, and the ways to a new one. */
export function Workbooks() {
  const [all, setAll] = useState<readonly Listed[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const theme = useTheme();
  const [minute, setMinute] = useState(0);
  const read = useCallback(async () => {
    try {
      const now = await list();
      setAll((was) => (JSON.stringify(was) === JSON.stringify(now) ? was : now));
      setProblem(null);
    } catch {
      setProblem('The canvas has stopped. The list is read again once it is back.');
    }
  }, []);
  useEffect(() => {
    void read();
    const [again, clock] = [
      setInterval(() => document.hidden || void read(), AGAIN),
      setInterval(() => setMinute((n) => n + 1), 60_000),
    ];
    const seen = () => document.hidden || void read();
    document.addEventListener('visibilitychange', seen);
    return () => {
      clearInterval(again);
      clearInterval(clock);
      document.removeEventListener('visibilitychange', seen);
    };
  }, [read]);
  // eslint-disable-next-line react-hooks/exhaustive-deps -- "5 min ago" moves on with the clock.
  const files = useMemo(() => all?.map(file(theme === 'dark')) ?? null, [all, minute, theme]);

  /** Does something to a file, and has the list show it before it is done. */
  const change = async <T,>(ask: object): Promise<T> => {
    const answer = await inFiles<T>(ask);
    await read();
    return answer;
  };

  const chooser = useRef<HTMLInputElement>(null);
  const [bringing, setBringing] = useState<string | null>(null);
  const slow = useSlow(!!bringing);
  const [failed, setFailed] = useState<string | null>(null);
  const [over, setOver] = useState(false);
  const bring = async (chosen: File | undefined) => {
    if (!chosen || bringing) return;
    setFailed(null);
    if (!isExcel(chosen.name)) return setFailed(refusal(chosen.name));
    setBringing(chosen.name);
    try {
      location.assign(opens((await importFile(chosen)).path));
    } catch (why) {
      // Claude reads the same words, with marks around names.
      setFailed((why instanceof Error ? why.message : String(why)).replaceAll('`', ''));
      setBringing(null);
    }
  };
  const drag = (e: DragEvent) => {
    if (!e.dataTransfer.types.includes('Files')) return;
    e.preventDefault();
    setOver(e.type === 'dragover');
    if (e.type === 'drop') void bring(e.dataTransfer.files[0]);
  };

  return (
    <TooltipProvider>
      <div
        className="sc-home"
        data-over={over || undefined}
        onDragOver={drag}
        onDragLeave={drag}
        onDrop={drag}
      >
        <FilesHome
          words={{ one: 'workbook', many: 'workbooks' }}
          files={files}
          problem={problem}
          onNew={async (title) => {
            const { path } = await inFiles<{ path: string }>({ do: 'new', title });
            location.assign(opens(path));
          }}
          onRename={async ({ path }, title) => {
            await change({ do: 'rename', path, title });
          }}
          onCopy={async ({ path }) => (await change<{ path: string }>({ do: 'copy', path })).path}
          onDelete={async ({ path }) => {
            const { back } = await change<{ back: string }>({ do: 'delete', path });
            return () => change({ do: 'restore', back });
          }}
        />
        <aside className="sc-home-import" aria-label="Excel files">
          <p>Have an Excel file? Drop it here to open it as a workbook, or choose it.</p>
          <Button size="sm" disabled={!!bringing} onClick={() => chooser.current?.click()}>
            Open an Excel file
          </Button>
          <input
            ref={chooser}
            type="file"
            hidden
            aria-label="Excel file"
            accept=".xlsx,.xlsm"
            onChange={(e) => {
              void bring(e.currentTarget.files?.[0]);
              e.currentTarget.value = '';
            }}
          />
          <p role="status">
            {bringing &&
              `Reading ${bringing}${slow ? '. A large file can take a minute, and it opens here by itself.' : ''}`}
          </p>
          {failed && <p role="alert">{failed}</p>}
        </aside>
      </div>
    </TooltipProvider>
  );
}
