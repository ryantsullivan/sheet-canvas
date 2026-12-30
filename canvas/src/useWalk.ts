import { THE_AI_FIRST } from '@canvas/design';
import { useEffect, useEffectEvent, useState } from 'react';
import { spoken, type Walk, type WalkStop, type Walks } from './walk';
import type { Keeper } from './words';

export interface Walking {
  walk: Walk;
  at: number;
  /** Counts the times that the person asked to see a stop. */
  asked: number;
  /** Whether the person started it, and not Claude. */
  takes: boolean;
}

/**
 * The walkthrough that the person is in. One that Claude gives starts by itself, once `isFree` says that
 * it interrupts nothing, and is where the person left it when the page opens again. `go` shows what a stop
 * is about, and says whether it could.
 */
export function useWalk(props: {
  walks: Walks;
  words: Keeper | undefined;
  isFree: boolean;
  /** Whether a link took the person to other cells, which one that they left halfway does not undo. */
  isElsewhere: boolean;
  go: (stop: WalkStop) => boolean;
  say: (words: string) => void;
}) {
  const { walks, words, isFree, isElsewhere, go, say } = props;
  const [on, setOn] = useState<{ id: string; at: number; asked: number; takes: boolean } | null>(
    null,
  );
  /** The last one of Claude's that began here, or did not have to. */
  const [begun, setBegun] = useState<string | null>(null);

  const walk = on && [walks.now, ...walks.kept].find((walk) => walk?.id === on.id);
  const at = walk ? Math.min(on.at, walk.stops.length - 1) : 0;
  const walking: Walking | null = on && walk?.stops[at] ? { ...on, walk, at } : null;

  const to = (walk: Walk, at: number, takes: boolean): boolean => {
    const stop = walk.stops[at];
    if (!stop || !go(stop)) return false;
    setOn((was) => ({ id: walk.id, at, asked: (was?.asked ?? 0) + 1, takes }));
    if (walk.id === walks.now?.id) words?.set('walked', { id: walk.id, at });
    return true;
  };

  const { now } = walks;
  const isNew = !!now?.stops.length && now.id !== begun;
  const begin = useEffectEvent(() => {
    const walked = words?.get('walked');
    const had = walked?.id === now!.id ? walked : null;
    setBegun(now!.id);
    if (had && (had.done || isElsewhere)) return;
    const at = Math.min(had?.at ?? 0, now!.stops.length - 1);
    if (to(now!, at, false))
      say(
        `${THE_AI_FIRST} walks you through the workbook. ${spoken(now!.stops[at]!)} F6 goes to the card.`,
      );
  });
  useEffect(() => {
    if (isNew && isFree) begin();
  }, [isNew, isFree, now?.id]);

  return {
    walking,
    start: (walk: Walk) => void to(walk, 0, true),
    step: (at: number) => {
      if (!walking || !to(walking.walk, at, walking.takes)) return;
      if (at !== walking.at) say(`${at + 1} of ${walking.walk.stops.length}. ${spoken(walking.walk.stops[at]!)}`); // prettier-ignore
    },
    close: () => {
      if (!walking) return;
      const { id } = walking.walk;
      if (id === now?.id) words?.set('walked', { id, at: walking.at, done: true });
      setOn(null);
    },
  };
}
