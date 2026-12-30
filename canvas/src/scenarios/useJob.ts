import { useCallback, useEffect, useRef, useState } from 'react';
import type { Answers, Jobs, ScenarioSource } from './source';

/** How long a job keeps the page before it draws and takes in what is typed. */
const SLICE = 12;
const PAUSE = 10;

export interface Worked<T> {
  answer: T | null;
  /** Why there is no answer. */
  why: string | null;
  /** The answer is of the workbook as it was. */
  old: boolean;
  running: boolean;
}

/** One job at a time of a kind, which goes on in slices until it has an answer. */
export function useJob<K extends keyof Jobs>(source: ScenarioSource, kind: K) {
  const [state, setState] = useState<Worked<Answers[K]>>({
    answer: null,
    why: null,
    old: false,
    running: false,
  });
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  /** Leaves off, and says that what is there is old. `why` is told when that left it unanswered. */
  const stop = useCallback((why: string | null = null) => {
    clearTimeout(timer.current);
    setState((was) => ({ ...was, why: was.running ? why : null, old: true, running: false }));
  }, []);
  const start = useCallback(
    (job: Jobs[K], onAnswer?: (answer: Answers[K]) => void) => {
      clearTimeout(timer.current);
      const fail = (why: string) => setState({ answer: null, why, old: false, running: false });
      const go = () => {
        const until = performance.now() + SLICE;
        do {
          const done = source.step(kind);
          if (!done) continue;
          if ('why' in done) return fail(done.why);
          setState({ answer: done.answer, why: null, old: false, running: false });
          return onAnswer?.(done.answer);
        } while (performance.now() < until);
        timer.current = setTimeout(go, PAUSE);
      };
      setState((was) => ({ ...was, why: null, old: true, running: true }));
      timer.current = setTimeout(() => {
        const refused = source.begin(kind, job);
        if (refused) fail(refused.why);
        else timer.current = setTimeout(go, PAUSE);
      }, PAUSE);
    },
    [source, kind],
  );
  useEffect(() => () => clearTimeout(timer.current), []);
  return { ...state, start, stop };
}
