import { useEffect, useState } from 'react';
import type { Impact, Pick, ReviewSource } from './source';

type Job = () => void;
const jobs: Job[] = [];
let timer: ReturnType<typeof setTimeout> | undefined;

/** One at a time with a pause between them, since each calculates the whole workbook. */
function next() {
  timer = undefined;
  jobs.shift()?.();
  if (jobs.length) timer = setTimeout(next, 10);
}
function later(job: Job): () => void {
  jobs.push(job);
  timer ??= setTimeout(next, 60);
  return () => {
    const at = jobs.indexOf(job);
    if (at >= 0) jobs.splice(at, 1);
  };
}

/**
 * What suggestions would do to the numbers as the workbook is now. `now` is false while that is being
 * worked out again: then the last answer shows, and nothing should be accepted on it. `ready` says
 * that they can be accepted.
 */
export function useImpact(
  review: ReviewSource,
  version: number,
  picks: Pick[] | null,
): { impact: Impact | null; now: boolean; ready: boolean } {
  const key = picks && JSON.stringify(picks);
  const [known, setKnown] = useState<{ key: string; version: number; impact: Impact | null }>();
  useEffect(() => {
    if (!key) return;
    return later(() => setKnown({ key, version, impact: review.impact(JSON.parse(key)) }));
  }, [review, key, version]);
  const same = known?.key === key ? known : undefined;
  const impact = same?.impact ?? null;
  const now = same?.version === version && !!impact;
  return { impact, now, ready: now && impact.takes > 0 };
}
