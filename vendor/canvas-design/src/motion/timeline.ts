// The timeline file of a scene, as docs/MOTION.md describes it.

/** A named ease, or the four numbers of a cubic Bézier curve. */
export type Ease = string | readonly [number, number, number, number];

/** `[at, value]` or `[at, value, ease]`. */
export type Key<Value = number | string> =
  readonly [at: number, value: Value] | readonly [at: number, value: Value, ease: Ease];

/** An entrance or an exit. */
export interface Move {
  at: number;
  dur: number;
  preset?: string;
  ease?: Ease;
  stagger?: number;
}

/** A part of a film: what plays from `in` to `out` in the file is on the frame from `at` on. */
export interface Piece {
  /** The file, by its path in the clip. */
  src: string;
  at: number;
  /** 0 when missing. */
  in?: number;
  out: number;
  /** Decibels that its sound is louder or softer. */
  gain?: number;
  /** Leaves its sound out. */
  muted?: boolean;
}

export interface Track {
  /** The pieces of a film, in time order, for an element that is a `Film`. */
  film?: readonly Piece[];
  enter?: Move;
  exit?: Move;
  origin?: readonly [number, number];
  x?: readonly Key<number>[];
  y?: readonly Key<number>[];
  scale?: readonly Key<number>[];
  scaleX?: readonly Key<number>[];
  scaleY?: readonly Key<number>[];
  rotate?: readonly Key<number>[];
  opacity?: readonly Key<number>[];
  draw?: readonly Key<number>[];
  blur?: readonly Key<number>[];
  fill?: readonly Key<string>[];
  stroke?: readonly Key<string>[];
  [own: `--${string}`]: readonly Key[];
}

export interface Camera {
  x?: readonly Key<number>[];
  y?: readonly Key<number>[];
  zoom?: readonly Key<number>[];
  rotate?: readonly Key<number>[];
}

export interface Timeline {
  version: 1;
  tracks?: Record<string, Track>;
  camera?: Camera;
}

/** Two times closer than this are the same moment: files hold whole milliseconds. */
export const SAME_TIME = 0.0005;

/** The time that a frame shows, from its number, so that nothing adds up over a long scene. */
export const frameTime = (frame: number, fps: number): number => frame / fps;

/** How far a film may be ahead of its time, because times in a file are rounded to a millisecond. */
const EARLY = 0.001;

/** The piece that is on the frame at a time, and the moment of its file that shows. */
export function pieceAt(
  pieces: readonly Piece[] | undefined,
  time: number,
): { piece: Piece; time: number } | null {
  const now = time + SAME_TIME;
  const piece = pieces?.findLast(({ at }) => at <= now);
  if (!piece) return null;
  const start = piece.in ?? 0;
  if (now >= piece.at + piece.out - start) return null;
  return { piece, time: start + time - piece.at + EARLY };
}

/** How many frames a scene of this length has. */
export const frameCount = (seconds: number, fps: number): number =>
  Math.max(1, Math.round((Math.round(seconds * 1000) * fps) / 1000));
