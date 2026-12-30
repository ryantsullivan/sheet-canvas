import type { OutlineRun } from './model';

/** Excel has seven levels, and so do the files. */
export const MOST_LEVELS = 7;

export interface Lines {
  from: number;
  to: number;
}

/** Rows or columns that open and close together. */
export interface Group extends Lines {
  level: number;
  closed: boolean;
}

/**
 * The groups that can be seen: all but those inside a closed one. Lines side by side are one group of
 * every level they reach, so lines at level 2 are in a group of level 1 too. The outer ones come first.
 */
export function groupsOf(runs: readonly OutlineRun[]): Group[] {
  const found: Group[] = [];
  let left = runs.filter((r) => r.level > 0).sort((a, b) => a.from - b.from);
  for (let level = 1; left.length; level++) {
    const groups: (Group & { runs: OutlineRun[] })[] = [];
    for (const run of left) {
      const group = groups.at(-1);
      if (group && run.from <= group.to + 1) {
        group.to = Math.max(group.to, run.to);
        group.runs.push(run);
      } else groups.push({ from: run.from, to: run.to, level, closed: false, runs: [run] });
    }
    left = [];
    for (const { runs: inside, ...group } of groups) {
      const own = lowest(inside);
      group.closed = inside.some((r) => r.closed && r.level === own);
      found.push(group);
      if (!group.closed) left.push(...inside.filter((r) => r.level > level));
    }
  }
  return found;
}

const lowest = (runs: readonly OutlineRun[]) => runs.reduce((n, r) => Math.min(n, r.level), 99);
const within = (a: Lines, b: Lines) => a.from >= b.from && a.to <= b.to;
const isIn = (at: number, r: Lines) => at >= r.from && at <= r.to;

/** The outline as pieces that lines either fill or stay out of, with the empty ones among them. */
function cut(runs: readonly OutlineRun[], lines: readonly Lines[]): OutlineRun[] {
  const starts = new Set<number>();
  for (const { from, to } of [...runs, ...lines]) starts.add(from).add(to + 1);
  const at = [...starts].sort((a, b) => a - b);
  const sorted = [...runs].sort((a, b) => a.from - b.from);
  let next = 0;
  return at.slice(0, -1).map((from, i) => {
    while (next < sorted.length - 1 && sorted[next]!.to < from) next++;
    const run = sorted[next];
    const on = run && isIn(from, run);
    return { from, to: at[i + 1]! - 1, level: on ? run.level : 0, closed: !!(on && run.closed) };
  });
}

/** What a change says about lines that it did not leave as they were. */
const changed = (was: readonly OutlineRun[], now: readonly OutlineRun[]) =>
  now.filter((r, i) => r.level !== was[i]!.level || r.closed !== was[i]!.closed);

/** Puts lines a level further in, or out. Nothing that shows is closed by it. */
export function regroup(
  runs: readonly OutlineRun[],
  lines: readonly Lines[],
  by: 1 | -1,
): OutlineRun[] {
  const was = cut(runs, lines);
  const shut = groupsOf(runs).filter((g) => g.closed);
  const now = was.map((run) => {
    if (!lines.some((l) => within(run, l))) return { ...run };
    const level = Math.max(0, Math.min(MOST_LEVELS, run.level + by));
    return { ...run, level, closed: level > 0 && run.closed };
  });
  settle(now, shut);
  return changed(was, now);
}

/** Opens every closed group that has lines which none of the groups closed before had. */
function settle(runs: OutlineRun[], shut: readonly Lines[]): void {
  for (let again = true; again;) {
    again = false;
    for (const group of groupsOf(runs)) {
      if (!group.closed || shut.some((s) => within(group, s))) continue;
      const inside = runs.filter((r) => r.level > 0 && within(r, group));
      const own = lowest(inside);
      for (const run of inside) if (run.level === own) run.closed = false;
      again = true;
    }
  }
}

/**
 * What to say about the outline once lines are taken away: groups that then meet are one, and it is
 * open unless they were all closed. Nothing when the outline is right as it is.
 */
export function afterRemoving(runs: readonly OutlineRun[], gone: readonly Lines[]): OutlineRun[] {
  // How many lines go before a place.
  const before = (at: number) =>
    gone.reduce((n, g) => n + Math.max(0, Math.min(at, g.to + 1) - g.from), 0);
  const left = <T extends Lines>(lines: readonly T[]): T[] =>
    lines.flatMap((l) => {
      const [from, to] = [l.from - before(l.from), l.to - before(l.to + 1)];
      return to >= from ? [{ ...l, from, to }] : [];
    });
  const was = left(runs);
  const shut: Lines[] = [];
  for (const { from, to } of left(groupsOf(runs).filter((g) => g.closed)).sort(
    (a, b) => a.from - b.from,
  )) {
    const last = shut.at(-1);
    if (last && from <= last.to + 1) last.to = Math.max(last.to, to);
    else shut.push({ from, to });
  }
  const now = was.map((run) => ({ ...run, closed: !!run.closed }));
  settle(now, shut);
  return now.filter((r, i) => r.closed !== !!was[i]!.closed);
}

/** Closes or opens one group. The groups in it stay as they are, for when it opens. */
export function fold(runs: readonly OutlineRun[], group: Lines, closed: boolean): OutlineRun[] {
  const inside = runs.filter((r) => r.level > 0 && within(r, group));
  const own = lowest(inside);
  return inside
    .filter((r) => r.level === own && !!r.closed !== closed)
    .map((r) => ({ ...r, closed }));
}

/** Shows the first `levels` levels, where 1 is the lines in no group, and closes the rest. */
export const foldTo = (runs: readonly OutlineRun[], levels: number): OutlineRun[] =>
  runs
    .filter((r) => r.level > 0 && !!r.closed !== r.level >= levels)
    .map((r) => ({ ...r, closed: r.level >= levels }));

/** The outline of new lines put before `at`: in every group that goes on on both sides of them. */
export function between(runs: readonly OutlineRun[], at: number, count: number): OutlineRun[] {
  const [before, after] = [at - 1, at].map((i) => runs.find((r) => isIn(i, r)));
  // Inside one run, the run itself grows.
  if (!before || !after || before === after) return [];
  const level = Math.min(before.level, after.level);
  return level > 0 ? [{ from: at, to: at + count - 1, level }] : [];
}
