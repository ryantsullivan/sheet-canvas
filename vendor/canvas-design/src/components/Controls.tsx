import {
  useEffect,
  useId,
  useRef,
  useState,
  type InputHTMLAttributes,
  type ReactNode,
} from 'react';
import { Popover } from 'radix-ui';
import clsx from 'clsx';
import { ChevronDown, Pipette } from '../icons';
import { ColorPicker } from './ColorPicker';
import { sixOf } from './hsv';
import { Button, LabelButton, Tooltip } from './Button';
import { CommandDropdown } from './CommandDropdown';
import type { MenuEntry } from './CommandItems';
import { byKeys, giveBackOrToContent, heldBefore, leaveGoneOn } from './focus';
import { useOutsideOnlyCloses } from './press';

/** Properties that belong together, under a short heading. */
export function PropertyGroup({
  label,
  bare,
  children,
}: {
  label: string;
  /** Without the heading, where something above says it already. */
  bare?: boolean;
  children: ReactNode;
}) {
  return (
    <div className="dc-property-group" role="group" aria-label={label}>
      {!bare && (
        <span className="dc-property-group-label" aria-hidden="true">
          {label}
        </span>
      )}
      {children}
    </div>
  );
}

/** One property: what it is called, and its control beside it. The control names itself. */
export function PropertyRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="dc-property">
      <span className="dc-property-label" aria-hidden="true">
        {label}
      </span>
      {children}
    </div>
  );
}

/** Whether the list of a field is showing, where the page draws it and gets its keys. */
const showsList = (select: HTMLSelectElement) =>
  CSS.supports('selector(:open)') && select.matches(':open');

/**
 * A list to choose one value from. It is a native `select`, drawn by the page where the browser
 * allows it. A value that is not in the list shows as it is, and `mixed` as "Mixed".
 */
export function Select({
  label,
  value,
  options,
  disabled,
  onChange,
}: {
  label: string;
  value: string;
  options: [value: string, name: string][];
  disabled?: boolean;
  onChange: (value: string) => void;
}) {
  const field = useRef<HTMLSelectElement>(null);
  useEffect(() => {
    // Escape closes the list, and not also the dialog around it, which listens before anything in it does.
    const keep = (e: KeyboardEvent) =>
      e.key === 'Escape' && field.current && showsList(field.current) && e.stopPropagation();
    addEventListener('keydown', keep, true);
    return () => removeEventListener('keydown', keep, true);
  }, []);
  return (
    <select
      ref={field}
      className="dc-field"
      aria-label={label}
      value={value}
      disabled={disabled}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => showsList(e.currentTarget) && e.stopPropagation()}
    >
      {!options.some(([v]) => v === value) && (
        <option value={value} disabled>
          {value === 'mixed' ? 'Mixed' : value}
        </option>
      )}
      {options.map(([v, name]) => (
        <option key={v} value={v}>
          {name}
        </option>
      ))}
    </select>
  );
}

type Checked = {
  checked: boolean;
  /** The things it is about differ. */
  mixed?: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
};

const indeterminate = (mixed: boolean) => (el: HTMLInputElement | null) => {
  if (el) el.indeterminate = mixed;
};

/** A box to tick, with its words. */
export function Checkbox({
  children,
  checked,
  mixed = false,
  disabled,
  onChange,
}: Checked & { children: ReactNode }) {
  return (
    <label className="dc-check">
      <input
        ref={indeterminate(mixed)}
        type="checkbox"
        checked={checked && !mixed}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
      {children}
    </label>
  );
}

/** One of a few choices, with its words. Those of one `name` go together: put them in a group with a name. */
export function Radio({
  name,
  children,
  checked,
  disabled,
  onChange,
}: {
  name: string;
  children: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onChange: () => void;
}) {
  return (
    <label className="dc-check">
      <input
        type="radio"
        className="dc-radio"
        name={name}
        checked={checked}
        disabled={disabled}
        onChange={onChange}
      />
      {children}
    </label>
  );
}

/** Something that is on or off, and changes at once. */
export function Switch({
  label,
  checked,
  mixed = false,
  disabled,
  onChange,
}: Checked & { label: string }) {
  return (
    <input
      ref={indeterminate(mixed)}
      type="checkbox"
      role="switch"
      className="dc-switch"
      aria-label={label}
      checked={checked && !mixed}
      disabled={disabled}
      onChange={(e) => onChange(e.target.checked)}
    />
  );
}

/** A slider. Say its value in words beside it, or in `aria-valuetext`. */
export function Range({
  label,
  className,
  ...rest
}: { label: string } & Omit<InputHTMLAttributes<HTMLInputElement>, 'type'>) {
  return (
    <input type="range" aria-label={label} className={clsx('dc-range', className)} {...rest} />
  );
}

export interface Swatch {
  value: string;
  /** The colour's name in the person's words. */
  name: string;
  /** Any CSS colour. Left out, it is drawn as no colour. */
  color?: string;
}

const look = (color: string | undefined) => (
  <span
    className="dc-swatch"
    data-none={color === undefined || undefined}
    style={color === undefined ? undefined : { background: color }}
  />
);

/** Colours to choose one from; the arrow keys move along them. */
export function Swatches({
  label,
  value,
  options,
  onChange,
  onPressed,
}: {
  label: string;
  value: string | undefined;
  options: Swatch[];
  onChange: (value: string) => void;
  /** One was pressed, also the one that is chosen already. The arrow keys only go past them. */
  onPressed?: () => void;
}) {
  const name = useId();
  return (
    <div role="radiogroup" aria-label={label} className="dc-swatches">
      {options.map((o) => (
        <Tooltip key={o.value} content={o.name} side="top">
          {/* The name is for the pointer; opened by the keys it would take the first Escape. */}
          <label onFocus={(e) => e.preventDefault()}>
            <input
              type="radio"
              name={name}
              aria-label={o.name}
              checked={value === o.value}
              onChange={() => onChange(o.value)}
              onClick={() => !byKeys() && onPressed?.()}
            />
            {look(o.color)}
          </label>
        </Tooltip>
      ))}
    </div>
  );
}

/** Starts the keys of a popover at the chosen swatch, so that the arrows go on from it. */
export function focusChosen(e: Event) {
  const chosen = (e.currentTarget as HTMLElement).querySelector<HTMLElement>(':checked');
  if (!chosen) return;
  e.preventDefault();
  chosen.focus();
}

/**
 * A colour: a swatch and the name of what is chosen now, with the others behind it. A press on one is a
 * finished choice: the list closes, and the keys go back to what had them before it was opened.
 */
export function ColorField({
  label,
  value,
  options,
  now,
  other,
  disabled,
  onChange,
}: {
  label: string;
  /** A value of the options, any other CSS colour, or `mixed`. */
  value: string | undefined;
  options: Swatch[];
  /** What a choice with no color of its own comes to here, such as the one the layout gives. */
  now?: string;
  /** Any other color can be picked too, or typed as its hex value. */
  other?: boolean;
  disabled?: boolean;
  onChange: (value: string) => void;
}) {
  const chosen = options.find((o) => o.value === value);
  const mixed = !chosen && (value === undefined || value === 'mixed');
  const name = chosen?.name ?? (mixed ? 'Mixed' : value);
  const given = chosen?.color ?? value;
  const [open, setOpen] = useState(false);
  // It does not come back by itself once the field can be used again.
  if (open && disabled) setOpen(false);
  const button = useRef<HTMLButtonElement>(null);
  const content = useRef<HTMLDivElement>(null);
  useOutsideOnlyCloses(open, content, () => setOpen(false), button);
  const from = useRef<ReturnType<typeof heldBefore>>(null);
  const pressed = useRef(false);
  return (
    <Popover.Root
      open={open}
      onOpenChange={(opens) => {
        setOpen(opens);
        if (!opens) return;
        from.current = byKeys() ? button.current : heldBefore();
        pressed.current = false;
      }}
    >
      <Popover.Trigger
        ref={button}
        className="dc-field dc-color-field"
        aria-label={`${label}: ${name}`}
        disabled={disabled}
      >
        {mixed ? (
          <span className="dc-swatch" data-mixed />
        ) : (
          look(chosen ? (chosen.color ?? now) : value)
        )}
        <span className="dc-color-name">{name}</span>
        <ChevronDown size={14} aria-hidden="true" />
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          ref={content}
          className="dc-menu dc-swatch-menu"
          aria-label={label}
          align="start"
          sideOffset={4}
          collisionPadding={8}
          onOpenAutoFocus={focusChosen}
          onCloseAutoFocus={(e) => {
            if (leaveGoneOn(e) || !pressed.current) return;
            giveBackOrToContent(from.current);
            // Where nothing took them, they go to the field.
            if (document.activeElement !== document.body) e.preventDefault();
          }}
        >
          <Swatches
            label={label}
            value={value}
            options={options}
            onChange={onChange}
            onPressed={() => {
              pressed.current = true;
              setOpen(false);
            }}
          />
          {/* What cannot be read as a hex value, such as a name of the kit, is not one to begin with. */}
          {other && (
            <OtherColor
              label={`${label}: another color`}
              value={given && sixOf(given) ? given : ''}
              onChange={onChange}
            />
          )}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

/** Any color, by hand or by its hex value, which is taken as soon as it is one. */
function OtherColor({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  const [typed, setTyped] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const shown = typed ?? value;
  const plain = sixOf(shown);
  // What was given can take a moment to come back, and until then it stands here.
  const [seen, setSeen] = useState(value);
  if (seen !== value) {
    setSeen(value);
    if (typed !== null && sixOf(typed) === sixOf(value)) setTyped(null);
  }
  const take = (text: string) => {
    setTyped(text);
    // Three signs can be the beginning of six, so those wait for Enter.
    if (sixOf(text) === text.trim().replace('#', '').toLowerCase()) onChange(`#${sixOf(text)}`);
  };
  return (
    <>
      <div className="dc-color-other">
        <button
          type="button"
          className="dc-picker-open"
          aria-label={`${label}, by hand`}
          aria-expanded={open}
          style={{ background: plain ? `#${plain}` : undefined }}
          onClick={() => setOpen(!open)}
        >
          <Pipette size={14} aria-hidden="true" />
        </button>
        <input
          className="dc-field"
          aria-label={label}
          aria-invalid={!plain && typed !== null && typed !== '' ? true : undefined}
          placeholder="#2456c7"
          spellCheck={false}
          maxLength={7}
          value={shown}
          onChange={(e) => take(e.target.value)}
          onBlur={() => setTyped(null)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter' || !plain) return;
            e.preventDefault();
            onChange(`#${plain}`);
            setTyped(null);
          }}
        />
      </div>
      {open && (
        <ColorPicker
          label={label}
          value={plain ? `#${plain}` : ''}
          onLook={setTyped}
          onChange={onChange}
        />
      )}
    </>
  );
}

/** A button that does its most likely thing at once, with its other ways in a menu beside it. */
export function SplitButton({
  label,
  icon,
  iconOnly,
  shortcut,
  disabled,
  onClick,
  menuLabel,
  groups,
}: {
  label: string;
  icon?: ReactNode;
  /** Shows only the icon, as where the window is narrow. The name stays for a screen reader. */
  iconOnly?: boolean;
  shortcut?: string;
  disabled?: boolean;
  onClick: () => void;
  /** The name of the menu's button, such as "More ways to present". */
  menuLabel: string;
  groups: MenuEntry[][];
}) {
  return (
    <span className="dc-split">
      <LabelButton
        size="sm"
        label={label}
        icon={icon}
        iconOnly={iconOnly}
        shortcut={shortcut}
        disabled={disabled}
        onClick={onClick}
      />
      <CommandDropdown
        label={menuLabel}
        tip={menuLabel}
        groups={groups}
        disabled={disabled}
        trigger={
          <Button size="sm" className="dc-split-more" aria-label={menuLabel} disabled={disabled}>
            <ChevronDown size={14} aria-hidden="true" />
          </Button>
        }
      />
    </span>
  );
}
