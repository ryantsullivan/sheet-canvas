import { useCallback, useEffect, useRef, useState } from 'react';
import type { Checked, CheckSource } from './check';

/** How long to wait after a change before the workbook is checked again. */
const SETTLE = 400;
/** A check that takes longer, in milliseconds, would hold up typing, so the person asks for the next one. */
const QUICK = 60;
/** The first check also has to get the code going, so it may take longer. */
const FIRST = 250;

export interface Check extends Checked {
  /** Why the workbook could not be checked. */
  problem?: string;
  /** The workbook changed since, so cells may have moved. */
  old: boolean;
  /** It changed, and is not checked again until someone asks. */
  waits: boolean;
  /** Checks it now, and gives what that found. */
  again: () => Checked['findings'];
}

interface Run extends Checked {
  problem?: string;
  at: number;
  took: number;
  first: boolean;
}

const NOTHING: Checked['findings'] = [];

function run(source: CheckSource, first: boolean): Run {
  const [at, from] = [source.version(), performance.now()];
  try {
    return { ...source.check(), at, took: performance.now() - from, first };
  } catch (why) {
    const problem = why instanceof Error ? why.message : 'Something went wrong.';
    return { findings: NOTHING, problem, at, took: performance.now() - from, first };
  }
}

/**
 * The findings for as long as `source` is given, which keep up with the workbook while that is quick and
 * someone sees them.
 */
export function useCheck(source: CheckSource | null, seen: boolean): Check | null {
  const [done, setDone] = useState<Run | null>(null);
  const [now, setNow] = useState(0);
  const ran = useRef(false);
  const again = useCallback(() => {
    if (!source) return NOTHING;
    const checked = run(source, !ran.current);
    ran.current = true;
    setDone(checked);
    return checked.findings;
  }, [source]);
  useEffect(() => {
    setDone(null);
    if (!source) return;
    setNow(source.version());
    // After the panel shows, as the page stands still meanwhile.
    const first = setTimeout(again);
    const stop = source.subscribe(() => setNow(source.version()));
    return () => {
      clearTimeout(first);
      stop();
    };
  }, [source, again]);

  const old = !!done && done.at !== now;
  // One that failed may have stopped the calculation, and would stop it again.
  const quick = !!done && !done.problem && done.took <= (done.first ? FIRST : QUICK);
  useEffect(() => {
    // Later changes do not put it off, or it would not come while they keep coming. One that came in
    // during a check makes that old at once, and the next one follows.
    if (!old || !quick || !seen) return;
    const timer = setTimeout(again, SETTLE);
    return () => clearTimeout(timer);
  }, [old, quick, seen, done, again]);
  return done && { ...done, old, waits: old && !quick, again };
}
