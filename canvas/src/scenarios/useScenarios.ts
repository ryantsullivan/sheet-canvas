import { useCallback, useEffect, useRef, useState } from 'react';
import type { Key, Outcome, ScenarioSource, ScenarioTable } from './source';

/** How long the workbook has to rest before the scenarios are calculated again. */
const REST = 200;
/** Between two of them, so that the page can draw and take in what is typed. */
const PAUSE = 10;

export interface Known {
  outcome: Outcome | null;
  /** False while it is worked out again for a workbook that has changed. */
  now: boolean;
}

/** The table, and what each scenario comes to, one after the other. */
export function useScenarios(
  source: ScenarioSource,
  version: number,
  also: readonly Key[],
  /** Whether anyone sees them. Nothing is calculated otherwise. */
  showing: boolean,
): {
  table: ScenarioTable | null;
  known: ReadonlyMap<string, Known>;
  /** Reads the table at once, after a change that the person made in it. */
  refresh: () => ScenarioTable | null;
} {
  const [table, setTable] = useState<ScenarioTable | null>(null);
  const [known, setKnown] = useState<ReadonlyMap<string, Known>>(new Map());
  const rows = useRef(also);
  useEffect(() => void (rows.current = also), [also]);
  const refresh = useCallback(() => {
    const table = source.table(rows.current);
    if (table) setTable(table);
    return table;
  }, [source]);

  useEffect(() => {
    // Before anything is calculated: old numbers never look like new ones.
    setKnown((was) => new Map([...was].map(([id, { outcome }]) => [id, { outcome, now: false }])));
    if (!showing) return;
    let timer: ReturnType<typeof setTimeout>;
    const next = (ids: string[]) => {
      const [id, ...rest] = ids;
      if (id === undefined) return;
      timer = setTimeout(() => {
        const outcome = source.outcome(id);
        setKnown((was) => new Map(was).set(id, { outcome, now: true }));
        next(rest);
      }, PAUSE);
    };
    timer = setTimeout(() => {
      const table = refresh();
      const sound = table?.scenarios.filter((s) => !s.problems.length) ?? [];
      const ids = sound.map((s) => s.id);
      setKnown((was) => new Map([...was].filter(([id]) => ids.includes(id))));
      next(ids);
    }, REST);
    return () => clearTimeout(timer);
  }, [source, version, refresh, showing]);
  useEffect(() => void refresh(), [refresh, also]);
  return { table, known, refresh };
}
