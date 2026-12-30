import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import {
  Button,
  IconButton,
  Menu,
  MenuRadioGroup,
  MenuRadioItem,
  Range,
  Switch,
  Tooltip,
} from '@canvas/design';
import { ChevronDown, Minus, Plus, TriangleAlert } from '@canvas/design/icons';
import type { ControlView, FilterValue, PresetView } from './model';

export type Tried = { filter: string; value: FilterValue }[];

/** What puts these controls back where they started. */
export const back = (controls: readonly ControlView[]): Tried =>
  controls.filter((one) => one.changed).map(({ cell }) => ({ filter: cell, value: null }));

export interface ControlsProps {
  controls: readonly ControlView[];
  presets: readonly PresetView[];
  readOnly?: boolean;
  /** Whether what they stand at can be made their start. */
  canKeep: boolean;
  /**
   * Sets controls by their cells, and says why when that cannot be done. With `more` it goes on with the
   * last call, as during a drag.
   */
  onTry: (values: Tried, more?: boolean) => string | null;
}

/** The assumptions of a dashboard, with a way back. */
export function Controls({ controls, presets, readOnly, canKeep, onTry }: ControlsProps) {
  const id = useId();
  const panel = useRef<HTMLElement>(null);
  const [wrong, setWrong] = useState<string | null>(null);
  const act = (values: Tried) => setWrong(onTry(values));
  const changed = back(controls);
  // The button that was pressed is off after this, and would take the focus with it.
  const all = (values: Tried) => {
    act(values);
    panel.current?.focus();
  };
  return (
    <aside className="sd-side" aria-labelledby={id} ref={panel} tabIndex={-1}>
      <h2 id={id}>Assumptions</h2>
      {presets.length > 0 && (
        <div className="sd-chips" role="group" aria-label="Presets">
          {presets.map((preset, at) => {
            const says = preset.problem ?? preset.note;
            const button = (
              <button
                key={at}
                type="button"
                aria-pressed={preset.on}
                aria-disabled={!!preset.problem || undefined}
                disabled={readOnly}
                onClick={() => {
                  if (preset.problem) return;
                  act(preset.values.map(([filter, value]) => ({ filter, value })));
                }}
              >
                {preset.name}
              </button>
            );
            return says ? (
              <Tooltip key={at} content={says}>
                {button}
              </Tooltip>
            ) : (
              button
            );
          })}
        </div>
      )}
      <div className="sd-knobs">
        {controls.map((control) => (
          <Knob
            key={control.cell}
            control={control}
            off={!!readOnly || !!control.fixed}
            onTry={onTry}
          />
        ))}
      </div>
      {wrong && (
        <p className="sd-invalid" role="alert">
          {wrong}
        </p>
      )}
      {/* Always there, so that nothing moves away under a hand on a slider. */}
      {!readOnly && (
        <div className="sd-back">
          <Button variant="ghost" size="sm" disabled={!changed.length} onClick={() => all(changed)}>
            Reset
          </Button>
          {canKeep && (
            <Button
              variant="ghost"
              size="sm"
              disabled={!changed.length}
              onClick={() => all(changed.map((one) => ({ ...one, value: { keep: true } })))}
            >
              Save as start
            </Button>
          )}
        </div>
      )}
    </aside>
  );
}

interface KnobProps {
  control: ControlView;
  /** It cannot be set, now or at all. */
  off: boolean;
  onTry: ControlsProps['onTry'];
}

interface KindProps extends Omit<KnobProps, 'onTry'> {
  /** Why it did not take what was typed. */
  wrong: string | null;
  onRight: () => void;
  onSet: (value: FilterValue, more?: boolean) => boolean;
}

function Knob({ control, off, onTry }: KnobProps) {
  // Each says for itself what it refused, for as long as that is still in its field.
  const [wrong, setWrong] = useState<string | null>(null);
  useEffect(() => setWrong(null), [control.value]);
  const onSet = (value: FilterValue, more?: boolean) => {
    const why = onTry([{ filter: control.cell, value }], more);
    setWrong(why);
    return why === null;
  };
  const Kind = { slider: Slider, number: NumberField, choice: Choice, toggle: Toggle }[
    control.control
  ];
  return (
    <div
      className="sd-knob"
      data-control={control.cell}
      data-kind={control.control}
      data-on={control.changed || undefined}
    >
      <Kind
        control={control}
        off={off}
        wrong={wrong}
        onRight={() => setWrong(null)}
        onSet={onSet}
      />
      {wrong ? (
        <p className="sd-invalid" role="alert">
          {wrong}
        </p>
      ) : (
        control.problem && (
          <p className="sd-doubt">
            <TriangleAlert size={14} aria-hidden /> {control.problem}
          </p>
        )
      )}
    </div>
  );
}

const Head = ({ label, children }: { label: ReactNode; children?: ReactNode }) => (
  <div className="sd-knob-head">
    <span>{label}</span>
    {children}
  </div>
);

/** How long a control goes by what it was set to while the answer is on its way, in milliseconds. */
const PATIENCE = 3000;

/** The number that a control was just set to, until the workbook has it too. */
function useHeld(number: number | undefined) {
  const [held, setHeld] = useState<number | null>(null);
  useEffect(() => {
    if (held === null) return;
    if (held === number) return setHeld(null);
    const done = setTimeout(() => setHeld(null), PATIENCE);
    return () => clearTimeout(done);
  }, [held, number]);
  return [held, setHeld] as const;
}

function Slider({ control, off, onSet }: KindProps) {
  const { min = 0, max = 1, step, number, start_number: start } = control;
  // Where the hand is. The workbook may take a moment to follow.
  const [held, setHeld] = useHeld(number);
  const dragging = useRef(false);
  const share = (n: number) => Math.min(1, Math.max(0, (n - min) / (max - min || 1)));
  const stop = () => (dragging.current = false);
  const go = (value: number) => {
    // What comes of one press, however far it goes, is one step to take back.
    if (onSet(value, dragging.current)) setHeld(value);
    dragging.current = true;
  };
  const uneven = isUneven(control);
  const now = held ?? number ?? min;
  return (
    <>
      <Head label={control.label}>
        <strong>{control.value}</strong>
      </Head>
      <div className="sd-track">
        {control.changed && start !== undefined && (
          <i aria-hidden style={{ left: `calc(8px + (100% - 16px) * ${share(start)})` }} />
        )}
        <Range
          label={control.label}
          aria-valuetext={control.value}
          min={min}
          max={max}
          step={uneven ? 'any' : step}
          value={now}
          disabled={off}
          onPointerUp={stop}
          onPointerCancel={stop}
          onKeyUp={stop}
          onBlur={stop}
          onChange={(e) => {
            const at = Number(e.target.value);
            const value = uneven ? snapped(control, at) : at;
            if (value !== now) go(value);
          }}
          onKeyDown={(e) => {
            const by = uneven && !e.altKey && !e.ctrlKey && !e.metaKey && KEYS[e.key];
            if (!by) return;
            e.preventDefault();
            const value = stepped({ ...control, number: now }, by);
            if (value !== now) go(value);
          }}
        />
      </div>
    </>
  );
}

/** A number without what binary fractions leave at its end. */
const tidy = (n: number) => Number(n.toPrecision(12));

/** The next number up or down, within the limits, or that many steps on. */
export function stepped(control: ControlView, by: number): number {
  const { number = control.min ?? 0, min = -Infinity, max = Infinity, step = 1 } = control;
  const from = Number.isFinite(min) ? min : 0;
  // To whole steps, so that one that is between two of them goes to the next.
  const along = tidy((number - from) / step);
  const next = by > 0 ? Math.floor(along) + by : Math.ceil(along) + by;
  return Math.min(max, Math.max(min, tidy(from + next * step)));
}

/** Whether the highest value lies between two steps, where the browser's own slider can't get. */
const isUneven = ({ min = 0, max = 1, step }: ControlView): boolean => {
  if (!step) return false;
  const along = (max - min) / step;
  return Math.abs(along - Math.round(along)) > 1e-6;
};

/** The step that is nearest to where the hand is, or the highest value. */
export function snapped({ min = 0, max = 1, step = 1 }: ControlView, at: number): number {
  const near = Math.min(max, tidy(min + Math.round((at - min) / step) * step));
  return Math.abs(max - at) < Math.abs(near - at) ? max : near;
}

const KEYS: Record<string, number> = {
  ArrowRight: 1,
  ArrowUp: 1,
  ArrowLeft: -1,
  ArrowDown: -1,
  PageUp: 10,
  PageDown: -10,
};

function NumberField({ control, off, wrong, onRight, onSet }: KindProps) {
  const id = useId();
  const [typed, setTyped] = useState<string | null>(null);
  const { min = -Infinity, max = Infinity } = control;
  // Several quick presses count on from each other, and not from an answer that is still on its way.
  const [held, setHeld] = useHeld(control.number);
  const number = held ?? control.number;
  // What was refused goes with its message, as when something else sets the control.
  useEffect(() => {
    if (wrong === null) setTyped(null);
  }, [wrong]);
  const take = () => {
    if (typed === null) return;
    if (typed.trim() === control.value || !typed.trim()) {
      setTyped(null);
      return onRight();
    }
    if (onSet(typed)) {
      setTyped(null);
      setHeld(null);
    }
  };
  const go = (by: 1 | -1, more?: boolean) => {
    setTyped(null);
    const next = stepped({ ...control, number }, by);
    if (next !== number && onSet(next, more)) setHeld(next);
  };
  return (
    <Head label={<label htmlFor={id}>{control.label}</label>}>
      <div className="sd-number">
        <IconButton
          label={`Less: ${control.label}`}
          size="sm"
          disabled={off || (number ?? 0) <= min}
          onClick={() => go(-1)}
        >
          <Minus size={14} />
        </IconButton>
        <input
          id={id}
          type="text"
          role="spinbutton"
          inputMode="decimal"
          autoComplete="off"
          aria-valuenow={number}
          aria-valuetext={control.value}
          aria-valuemin={control.min}
          aria-valuemax={control.max}
          aria-invalid={!!wrong}
          disabled={off}
          value={typed ?? control.value}
          onFocus={(e) => e.target.select()}
          onChange={(e) => setTyped(e.target.value)}
          onBlur={take}
          onKeyDown={(e) => {
            if (e.key === 'Enter') take();
            else if (e.key === 'Escape' && (typed !== null || wrong)) {
              e.stopPropagation();
              setTyped(null);
              onRight();
            } else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
              e.preventDefault();
              go(e.key === 'ArrowUp' ? 1 : -1, e.repeat);
            }
          }}
        />
        <IconButton
          label={`More: ${control.label}`}
          size="sm"
          disabled={off || (number ?? 0) >= max}
          onClick={() => go(1)}
        >
          <Plus size={14} />
        </IconButton>
      </div>
    </Head>
  );
}

/** Whether options stand side by side. `crates/sheet-live/src/controls.rs` has the same rule. */
const isShort = (options: readonly string[]) =>
  options.length >= 2 && options.length <= 4 && [...options.join('')].length <= 24;

function Choice({ control, off, onSet }: KindProps) {
  const id = useId();
  const options = control.options ?? [];
  if (isShort(options))
    return (
      <>
        <Head label={<span id={id}>{control.label}</span>} />
        <div className="sd-segments" role="radiogroup" aria-labelledby={id}>
          {options.map((option, at) => (
            <label key={at}>
              <input
                type="radio"
                name={id}
                checked={option === control.value}
                disabled={off}
                onChange={() => onSet(option)}
              />
              <span>{option}</span>
            </label>
          ))}
        </div>
      </>
    );
  return (
    <>
      <Head label={<span id={id}>{control.label}</span>} />
      <Menu
        align="start"
        label={control.label}
        trigger={
          <button
            type="button"
            className="sd-control"
            disabled={off}
            aria-label={`${control.label}: ${control.value}`}
          >
            <strong>{control.value}</strong>
            <ChevronDown size={14} aria-hidden />
          </button>
        }
      >
        <div className="sd-options">
          <MenuRadioGroup value={control.value} onValueChange={(option) => onSet(option)}>
            {options.map((option, at) => (
              <MenuRadioItem key={at} value={option}>
                {option}
              </MenuRadioItem>
            ))}
          </MenuRadioGroup>
          {!!control.more && (
            <p className="sd-more">
              {control.more} more are not listed. Type one into {control.cell}.
            </p>
          )}
        </div>
      </Menu>
    </>
  );
}

function Toggle({ control, off, onSet }: KindProps) {
  const on = control.value === 'TRUE';
  return (
    <Head label={control.label}>
      <Switch label={control.label} checked={on} disabled={off} onChange={(on) => onSet(on)} />
    </Head>
  );
}
