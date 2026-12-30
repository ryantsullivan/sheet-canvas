// What a scene's code can import: the time, the values of its own properties, and random numbers that
// are the same on every render. A frame has to depend on nothing but the scene's files and the time.
import { createContext, createElement, useContext, type ReactNode } from 'react';
import { ownValue, valueAt, type KitMotion } from './pose';
import { pieceAt, type Key, type Timeline } from './timeline';

/** What shows films. A page plays them, and what draws one picture after another has their frames. */
export interface Films {
  /** The address of a film to play, by its name in the timeline. */
  address?(src: string): string | undefined;
  /** The address of the picture that a film shows at a moment of its file. */
  still?(element: string, src: string, time: number): string | undefined;
}

export interface Moment {
  /** Seconds from the start of the scene. */
  time: number;
  /** How long the scene lasts, in seconds. */
  length: number;
  width: number;
  height: number;
  timeline: Timeline;
  kit: KitMotion;
  films: Films;
  /** Called by what draws something else at another time. */
  onRead: () => void;
}

export const MomentContext = createContext<Moment | null>(null);

function useMoment(): Moment {
  const moment = useContext(MomentContext);
  if (!moment) throw new Error('This only works in a scene that is playing.');
  return moment;
}

/** The time in seconds from the start of the scene. What reads it is drawn again for every frame. */
export function useTime(): number {
  const { time, onRead } = useMoment();
  onRead();
  return time;
}

/** The size of the frame in the scene's pixels, and the length of the scene in seconds. */
export function useFrame(): { width: number; height: number; length: number } {
  const { width, height, length } = useMoment();
  return { width, height, length };
}

/** The value now of a property of the scene's own, from the timeline: `useValue('total', '--level', 0)`. */
export function useValue<Value extends number | string>(
  id: string,
  name: `--${string}`,
  otherwise: Value,
): Value {
  const { timeline, time, kit, onRead } = useMoment();
  onRead();
  const value = ownValue(timeline, id, name, time, kit);
  return typeof value === typeof otherwise ? (value as Value) : otherwise;
}

/** The value now of keyframes that the scene works out itself. Knows the eases of the kit too. */
export function useKeyframes<Value extends number | string>(keys: readonly Key<Value>[]): Value {
  const { time, kit, onRead } = useMoment();
  onRead();
  return valueAt(keys, time, kit);
}

export interface FilmProps {
  /** Its track in the timeline has the film. */
  'data-dc-id': string;
  x?: number;
  y?: number;
  width: number;
  height: number;
  /** Fill the box and lose what is outside it, or show all. `cover` when missing. */
  fit?: 'cover' | 'contain';
  /** Which part shows when it fills the box: its left or its top, the middle, or its right or its bottom. */
  align?: 'start' | 'middle' | 'end';
  [attribute: string]: unknown;
}

/**
 * A film, as the `film` of its track says: which file, from when, and which part of it. It shows nothing
 * when no piece is on.
 */
export function Film({
  fit = 'cover',
  align = 'middle',
  children: _,
  ...rest
}: FilmProps): ReactNode {
  const { timeline, time, films, onRead } = useMoment();
  onRead();
  const id = rest['data-dc-id'];
  if (!id) throw new Error('A Film needs a data-dc-id. Its track in the timeline has the film.');
  const pieces = timeline.tracks?.[id]?.film ?? [];
  const now = pieceAt(pieces, time);
  if (films.still) {
    const href = now && films.still(id, now.piece.src, now.time);
    if (!href) return createElement('rect', { ...rest, fill: 'none', stroke: 'none' });
    const side = { start: 'Min', middle: 'Mid', end: 'Max' }[align] ?? 'Mid';
    const preserveAspectRatio = `x${side}Y${side} ${fit === 'cover' ? 'slice' : 'meet'}`;
    return createElement('image', { ...rest, preserveAspectRatio, href });
  }
  const files = [...new Set(pieces.map((piece) => piece.src))];
  const videos = files.map((src) => {
    const on = now?.piece.src === src;
    // What comes next waits at its first moment, so that it is there when its time comes.
    const next = pieces.find((piece) => piece.src === src && piece.at > time) ?? pieces[0]!;
    return createElement('video', {
      key: src,
      src: films.address?.(src),
      muted: true,
      playsInline: true,
      preload: 'auto',
      'data-time': on ? now.time : (next.in ?? 0),
      'data-waits': on ? undefined : '',
      style: {
        display: on ? 'block' : 'none',
        width: rest.width,
        height: rest.height,
        objectFit: fit,
        objectPosition: { start: '0 0', middle: undefined, end: '100% 100%' }[align],
      },
    });
  });
  return createElement('foreignObject', rest, ...videos);
}

/** The value of keyframes at any time. Knows only the eases that every kit has. */
export const at = <Value extends number | string>(
  keys: readonly Key<Value>[],
  time: number,
): Value => valueAt(keys, time);

/** Numbers from 0 to 1 that look random and are the same for the same seed. */
export function random(seed: number | string): () => number {
  let state = 0x811c9dc5;
  for (const letter of String(seed)) {
    state = Math.imul(state ^ letter.codePointAt(0)!, 0x01000193);
  }
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state);
    mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
  };
}
