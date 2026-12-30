import { useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';
import { fromHsv, toHsv, type Hsv } from './hsv';

interface PadProps {
  className: string;
  label: string;
  /** What a screen reader says for where it is. */
  text: string;
  now: number;
  max: number;
  /** Where the handle is, as parts of the width and height. */
  at: { x: number; y: number };
  color: string;
  onMove: (to: { x: number; y: number }) => void;
  /** Steps with the arrows, as parts of the whole. */
  onStep: (dx: number, dy: number) => void;
}

const within = (n: number) => Math.min(1, Math.max(0, n));

/** An area with a handle that is dragged, pressed to, or moved with the arrow keys. */
function Pad({ className, label, text, now, max, at, color, onMove, onStep }: PadProps) {
  const area = useRef<HTMLDivElement>(null);
  const move = (e: PointerEvent) => {
    const box = area.current!.getBoundingClientRect();
    onMove({
      x: within((e.clientX - box.left) / box.width),
      y: within((e.clientY - box.top) / box.height),
    });
  };
  const onKeyDown = (e: KeyboardEvent) => {
    const by = e.shiftKey ? 0.1 : 0.01;
    const step = {
      ArrowLeft: [-by, 0],
      ArrowRight: [by, 0],
      ArrowUp: [0, -by],
      ArrowDown: [0, by],
    }[e.key];
    if (!step) return;
    e.preventDefault();
    onStep(step[0]!, step[1]!);
  };
  return (
    <div
      ref={area}
      className={className}
      role="slider"
      tabIndex={0}
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={max}
      aria-valuenow={Math.round(now)}
      aria-valuetext={text}
      onKeyDown={onKeyDown}
      onPointerDown={(e) => {
        if (e.button) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        move(e);
      }}
      onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && move(e)}
    >
      <span
        className="sc-color-handle"
        style={{ left: `${at.x * 100}%`, top: `${at.y * 100}%`, background: color }}
      />
    </div>
  );
}

/** Chooses any color by eye: how strong and bright it is in the area, and its hue on the strip. */
export function ColorPicker({
  color,
  onChange,
}: {
  /** As `#rrggbb`. */
  color: string;
  onChange: (color: string) => void;
}) {
  // Gray has no hue and black no strength either, so those stay where the person left them.
  const [held, setHeld] = useState<Hsv>(() => toHsv(color));
  const hsv = fromHsv(held) === color ? held : toHsv(color);
  const { h, s, v } = hsv;
  const take = (to: Partial<Hsv>) => {
    const next = { ...hsv, ...to };
    setHeld(next);
    onChange(fromHsv(next));
  };
  const pure = fromHsv({ h, s: 1, v: 1 });
  const percent = (n: number) => `${Math.round(n * 100)}%`;
  return (
    <div className="sc-color-picker">
      <div style={{ color: pure }}>
        <Pad
          className="sc-color-area"
          label="Strength and brightness"
          text={`Strength ${percent(s)}, brightness ${percent(v)}`}
          now={s * 100}
          max={100}
          at={{ x: s, y: 1 - v }}
          color={color}
          onMove={({ x, y }) => take({ s: x, v: 1 - y })}
          onStep={(dx, dy) => take({ s: within(s + dx), v: within(v - dy) })}
        />
      </div>
      <Pad
        className="sc-color-hue"
        label="Hue"
        text={`${Math.round(h)} degrees`}
        now={h}
        max={360}
        at={{ x: h / 360, y: 0.5 }}
        color={pure}
        onMove={({ x }) => take({ h: x * 360 })}
        onStep={(dx, dy) => take({ h: Math.min(360, Math.max(0, h + (dx - dy) * 360)) })}
      />
    </div>
  );
}
