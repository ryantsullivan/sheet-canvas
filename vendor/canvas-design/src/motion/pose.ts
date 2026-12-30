// Where a track has an element at a moment. Pure functions of the timeline and the time.
import { eased } from './ease';
import {
  SAME_TIME,
  type Camera,
  type Ease,
  type Key,
  type Move,
  type Timeline,
  type Track,
} from './timeline';

/** How an element differs from how it was drawn. */
export interface Pose {
  x: number;
  y: number;
  scaleX: number;
  scaleY: number;
  rotate: number;
  opacity: number;
  draw: number;
  blur: number;
}

/**
 * What a preset does: how the element is when it starts to arrive, and when it has left. `x` and `y`
 * are parts of the frame's height.
 */
export interface Preset {
  enter: Partial<Pose>;
  exit: Partial<Pose>;
  origin?: readonly [number, number];
  ease?: Ease;
}

/** What a kit adds. */
export interface KitMotion {
  presets?: Readonly<Record<string, Preset>>;
  eases?: Readonly<Record<string, Ease>>;
}

const STEP = 0.04;
const same = (pose: Partial<Pose>): Preset => ({ enter: pose, exit: pose });
const past = (x: number, y: number): Preset => ({
  enter: { opacity: 0, x: -x * STEP, y: -y * STEP },
  exit: { opacity: 0, x: x * STEP, y: y * STEP },
});

/** The entrances and exits every kit has. */
export const PRESETS: Readonly<Record<string, Preset>> = {
  cut: same({}),
  fade: same({ opacity: 0 }),
  rise: past(0, -1),
  drop: past(0, 1),
  'slide-left': past(-1, 0),
  'slide-right': past(1, 0),
  scale: same({ opacity: 0, scaleX: 0.8, scaleY: 0.8 }),
  'grow-up': { ...same({ scaleY: 0 }), origin: [0.5, 1] },
  'grow-right': { ...same({ scaleX: 0 }), origin: [0, 0.5] },
  draw: same({ draw: 0 }),
};

const mix = (a: number, b: number, part: number) => a + (b - a) * part;

const channels = (colour: string): number[] | null => {
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.exec(colour)?.[1];
  if (!hex) return null;
  const long = hex.length === 3 ? hex.replace(/./g, '$&$&') : hex;
  return (long + 'ff')
    .slice(0, 8)
    .match(/../g)!
    .map((two) => parseInt(two, 16));
};

function between(a: number | string, b: number | string, part: number): number | string {
  if (typeof a === 'number' && typeof b === 'number') return mix(a, b, part);
  const [from, to] = [channels(String(a)), channels(String(b))];
  // A text stays until the time of the next one, however its ease gets there.
  if (!from || !to) return a;
  const mixed = from.map((c, i) => Math.min(255, Math.max(0, Math.round(mix(c, to[i]!, part)))));
  const hex = mixed.map((c) => c.toString(16).padStart(2, '0')).join('');
  return `#${hex.endsWith('ff') ? hex.slice(0, 6) : hex}`;
}

/** The value that keyframes give at a time. */
export function valueAt<Value extends number | string>(
  keys: readonly Key<Value>[],
  time: number,
  kit: KitMotion = {},
): Value {
  const next = keys.findIndex(([at]) => at - SAME_TIME > time);
  const last = keys[(next < 0 ? keys.length : next) - 1];
  if (!last) return keys[0]![1];
  if (next < 0) return last[1];
  const to = keys[next]!;
  const part = (time - last[0]) / (to[0] - last[0]);
  // A moment that is the same as the keyframe's is not before it.
  const far = eased(to[2] ?? 'in-out', part, kit.eases);
  return between(last[1], to[1], far) as Value;
}

/** How far a move has come, from 0 to 1. */
const progress = (move: Move, start: number, time: number) =>
  move.dur < SAME_TIME ? Number(time > start - SAME_TIME) : (time - start) / move.dur;

export interface Posed extends Pose {
  /** Not on the frame yet, or not any more. */
  hidden: boolean;
  origin: readonly [number, number];
  fill?: string;
  stroke?: string;
}

const presetOf = (move: Move | undefined, kit: KitMotion): Preset | undefined => {
  const name = move && (move.preset ?? 'fade');
  if (!name) return undefined;
  if (kit.presets && Object.hasOwn(kit.presets, name)) return kit.presets[name];
  return (Object.hasOwn(PRESETS, name) && PRESETS[name]) || PRESETS.fade;
};

/** Where a track has its element. `copy` is which one it is, for an element drawn in a loop. */
export function poseAt(
  track: Track,
  time: number,
  height: number,
  kit: KitMotion = {},
  copy = 0,
): Posed {
  const at = (keys: readonly Key<number>[] | undefined, rest: number) =>
    keys?.length ? valueAt(keys, time, kit) : rest;
  const size = at(track.scale, 1);
  const pose: Posed = {
    hidden: false,
    origin: [0.5, 0.5],
    x: at(track.x, 0),
    y: at(track.y, 0),
    scaleX: size * at(track.scaleX, 1),
    scaleY: size * at(track.scaleY, 1),
    rotate: at(track.rotate, 0),
    opacity: at(track.opacity, 1),
    draw: at(track.draw, 1),
    blur: at(track.blur, 0),
  };
  if (track.fill?.length) pose.fill = valueAt(track.fill, time, kit);
  if (track.stroke?.length) pose.stroke = valueAt(track.stroke, time, kit);

  const presets = [presetOf(track.enter, kit), presetOf(track.exit, kit)] as const;
  /** `there` is 1 when the element is all there, and 0 when it is as the preset has it. */
  const apply = (away: Partial<Pose>, there: number) => {
    pose.x += mix((away.x ?? 0) * height, 0, there);
    pose.y += mix((away.y ?? 0) * height, 0, there);
    pose.rotate += mix(away.rotate ?? 0, 0, there);
    pose.blur += mix(away.blur ?? 0, 0, there);
    pose.scaleX *= mix(away.scaleX ?? 1, 1, there);
    pose.scaleY *= mix(away.scaleY ?? 1, 1, there);
    pose.opacity *= mix(away.opacity ?? 1, 1, there);
    pose.draw *= mix(away.draw ?? 1, 1, there);
  };
  const { enter, exit } = track;
  if (enter && presets[0]) {
    const start = enter.at + copy * (enter.stagger ?? 0);
    pose.hidden = time <= start - SAME_TIME;
    const ease = enter.ease ?? presets[0].ease ?? 'out';
    apply(presets[0].enter, eased(ease, progress(enter, start, time), kit.eases));
  }
  if (exit && presets[1]) {
    const start = exit.at + copy * (exit.stagger ?? 0);
    pose.hidden ||= time > start + exit.dur - SAME_TIME;
    const ease = exit.ease ?? presets[1].ease ?? 'in';
    apply(presets[1].exit, 1 - eased(ease, progress(exit, start, time), kit.eases));
  }
  // Leaving by a preset with an edge of its own uses that edge once the exit has begun.
  const leaving = exit && time > exit.at + copy * (exit.stagger ?? 0) - SAME_TIME;
  const turning = leaving ? (presets[1]?.origin ?? presets[0]?.origin) : presets[0]?.origin;
  pose.origin = track.origin ?? turning ?? pose.origin;
  pose.opacity = Math.min(1, Math.max(0, pose.opacity));
  pose.draw = Math.min(1, Math.max(0, pose.draw));
  pose.blur = Math.max(0, pose.blur);
  return pose;
}

/** Whether a track can ever scale or turn its element, which needs to know the element's box. */
export function turns(track: Track, kit: KitMotion = {}): boolean {
  const moves = (pose: Partial<Pose> | undefined) =>
    pose?.scaleX !== undefined || pose?.scaleY !== undefined || pose?.rotate !== undefined;
  return Boolean(
    track.scale ??
    track.scaleX ??
    track.scaleY ??
    track.rotate ??
    (moves(presetOf(track.enter, kit)?.enter) || moves(presetOf(track.exit, kit)?.exit)),
  );
}

export interface View {
  x: number;
  y: number;
  zoom: number;
  rotate: number;
}

/** The least that a timeline may ask for. */
const LEAST_ZOOM = 0.01;

/** What the camera sees at a time. */
export function viewAt(
  camera: Camera | undefined,
  time: number,
  size: { width: number; height: number },
  kit: KitMotion = {},
): View {
  const at = (keys: readonly Key<number>[] | undefined, rest: number) =>
    keys?.length ? valueAt(keys, time, kit) : rest;
  return {
    x: at(camera?.x, size.width / 2),
    y: at(camera?.y, size.height / 2),
    // An ease that goes too far must not turn the scene over.
    zoom: Math.max(LEAST_ZOOM, at(camera?.zoom, 1)),
    rotate: at(camera?.rotate, 0),
  };
}

/** The value of a property of the scene's own at a time. */
export function ownValue(
  timeline: Timeline,
  id: string,
  name: `--${string}`,
  time: number,
  kit: KitMotion = {},
): number | string | undefined {
  const keys = timeline.tracks?.[id]?.[name];
  return keys?.length ? valueAt(keys, time, kit) : undefined;
}
