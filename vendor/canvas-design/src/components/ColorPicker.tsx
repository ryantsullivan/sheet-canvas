import { useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react';
import { hexOf, hsvOf, type Hsv } from './hsv';

/** Where it begins when there is no color yet. */
const FIRST = '#2456c7';
const within = (n: number) => Math.min(1, Math.max(0, n));
const percent = (n: number) => Math.round(n * 100);

/**
 * Any colour: an area for how strong and how light it is, and its hue under that. `onLook` hears all along the
 * way, and `onChange` once at the end of a drag, so that it is one step to undo.
 */
export function ColorPicker({
  label,
  value,
  onLook,
  onChange,
}: {
  label: string;
  /** A hex value, or nothing where there is no one color yet. */
  value: string;
  onLook?: (value: string) => void;
  onChange: (value: string) => void;
}) {
  const [now, setNow] = useState<Hsv>(() => hsvOf(value || FIRST));
  const [seen, setSeen] = useState(value);
  /** What was given last, since `value` can go along with a drag. */
  const [given, setGiven] = useState(value);
  /** Whether the person moved something since then. Only passing by with Tab chooses nothing. */
  const moved = useRef(false);
  // A colour from elsewhere. What it is itself about to be keeps its hue, which a grey has not.
  if (seen !== value) {
    setSeen(value);
    if (hexOf(now) !== value) {
      setNow(hsvOf(value, now));
      setGiven(value);
    }
  }
  const look = (to: Hsv) => {
    moved.current = true;
    setNow(to);
    onLook?.(hexOf(to));
  };
  const take = (to: Hsv) => {
    moved.current = false;
    const hex = hexOf(to);
    if (hex === given) return;
    setGiven(hex);
    onChange(hex);
  };
  const at = (e: PointerEvent<HTMLElement>): Hsv => {
    const r = e.currentTarget.getBoundingClientRect();
    return {
      ...now,
      s: within((e.clientX - r.x) / r.width),
      v: 1 - within((e.clientY - r.y) / r.height),
    };
  };
  const step = (e: KeyboardEvent) => {
    const by = e.shiftKey ? 0.1 : 0.01;
    const ways: Record<string, [s: number, v: number]> = {
      ArrowLeft: [-by, 0],
      ArrowRight: [by, 0],
      ArrowUp: [0, by],
      ArrowDown: [0, -by],
    };
    const way = ways[e.key];
    if (!way) return;
    e.preventDefault();
    look({ ...now, s: within(now.s + way[0]), v: within(now.v + way[1]) });
  };
  const done = () => moved.current && take(now);
  return (
    <div className="dc-picker" style={{ '--hue': now.h } as CSSProperties}>
      <div
        className="dc-picker-area"
        role="slider"
        tabIndex={0}
        aria-label={`${label}: how strong and how light`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent(now.s)}
        aria-valuetext={`${percent(now.s)}% strong, ${percent(now.v)}% light`}
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          look(at(e));
        }}
        onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && look(at(e))}
        onPointerUp={(e) => {
          if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
          look(at(e));
          take(at(e));
        }}
        onPointerCancel={done}
        onKeyDown={step}
        onKeyUp={done}
        onBlur={done}
      >
        <span
          style={{ left: `${now.s * 100}%`, top: `${(1 - now.v) * 100}%`, background: hexOf(now) }}
        />
      </div>
      <input
        type="range"
        className="dc-range dc-picker-hue"
        aria-label={`${label}: hue`}
        min={0}
        max={359}
        value={Math.round(now.h)}
        onChange={(e) => look({ ...now, h: Number(e.target.value) })}
        onPointerUp={done}
        onKeyUp={done}
        onBlur={done}
      />
    </div>
  );
}
