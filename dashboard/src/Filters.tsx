import { useEffect, useId, useRef, useState } from 'react';
import { Popover } from 'radix-ui';
import { Button, Menu, MenuRadioGroup, MenuRadioItem, Tooltip } from '@canvas/design';
import { ChevronDown, TriangleAlert } from '@canvas/design/icons';
import { periodText, presets, today } from './dates';
import { Month } from './Month';
import type { FilterValue, FilterView } from './model';

export const ALL = 'All';

/** Whether a filter leaves something out. */
export function narrows(filter: FilterView): boolean {
  if (filter.control === 'choice') return filter.value !== ALL;
  if (filter.control === 'toggle') return filter.value === 'TRUE';
  // Even a period around all the data leaves out the rows without a date, and those still to come.
  return !!filter.value || !!filter.to;
}

/** What sets a filter so that it leaves nothing out. */
export function cleared(filter: FilterView): FilterValue {
  if (filter.control === 'choice') return ALL;
  if (filter.control === 'toggle') return false;
  return { from: '', to: '' };
}

export interface FiltersProps {
  filters: readonly FilterView[];
  readOnly?: boolean;
  onChoose: (values: { filter: string; value: FilterValue }[]) => void;
}

export function Filters({ filters, readOnly, onChoose }: FiltersProps) {
  if (filters.length === 0) return null;
  const open = filters
    .filter(narrows)
    .map((filter) => ({ filter: filter.cell, value: cleared(filter) }));
  return (
    <div className="sd-filters" role="group" aria-label="Filters">
      {filters.map((filter) => {
        const Control = { choice: Choice, dates: Dates, toggle: Toggle }[filter.control];
        return (
          <div
            className="sd-filter"
            key={filter.cell}
            data-filter={filter.cell}
            data-on={narrows(filter) || undefined}
          >
            <Control
              filter={filter}
              readOnly={readOnly}
              onChoose={(value) => onChoose([{ filter: filter.cell, value }])}
            />
            {filter.problem && (
              <Tooltip content={filter.problem}>
                <span className="sd-wrong" tabIndex={0} role="img" aria-label={filter.problem}>
                  <TriangleAlert size={14} />
                </span>
              </Tooltip>
            )}
          </div>
        );
      })}
      {open.length > 0 && !readOnly && (
        <Button variant="ghost" size="sm" className="sd-clear" onClick={() => onChoose(open)}>
          {open.length === 1 ? 'Clear filter' : 'Clear filters'}
        </Button>
      )}
    </div>
  );
}

interface ControlProps {
  filter: FilterView;
  readOnly?: boolean;
  onChoose: (value: FilterValue) => void;
}

function Choice({ filter, readOnly, onChoose }: ControlProps) {
  const options = filter.options ?? [];
  // A value that is not an option still shows as what is chosen.
  return (
    <Menu
      align="start"
      label={filter.label}
      trigger={
        <button type="button" className="sd-control" disabled={readOnly}>
          <span>{filter.label}</span>
          <strong>{filter.value}</strong>
          <ChevronDown size={14} aria-hidden />
        </button>
      }
    >
      <div className="sd-options">
        <MenuRadioGroup value={filter.value} onValueChange={onChoose}>
          {[ALL, ...options].map((option, at) => (
            <MenuRadioItem key={at} value={option}>
              {option}
            </MenuRadioItem>
          ))}
        </MenuRadioGroup>
        {!!filter.more && (
          <p className="sd-more">
            {filter.more} more are not listed. Type one into {filter.cell}.
          </p>
        )}
      </div>
    </Menu>
  );
}

function Toggle({ filter, readOnly, onChoose }: ControlProps) {
  const on = filter.value === 'TRUE';
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      className="sd-control sd-switch"
      disabled={readOnly}
      onClick={() => onChoose(!on)}
    >
      <i aria-hidden />
      <span>{filter.label}</span>
    </button>
  );
}

function Dates({ filter, readOnly, onChoose }: ControlProps) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  // The click that puts the panel away does nothing else, as with the menus.
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      const { target } = e;
      if (!(target instanceof Node)) return;
      if (panel.current?.contains(target) || button.current?.contains(target)) return;
      e.preventDefault();
      e.stopPropagation();
      setOpen(false);
    };
    document.addEventListener('click', away, true);
    return () => document.removeEventListener('click', away, true);
  }, [open]);
  const text = periodText(filter.value, filter.to ?? '');
  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild>
        <button ref={button} type="button" className="sd-control" disabled={readOnly}>
          <span>{filter.label}</span>
          <strong>{text}</strong>
          <ChevronDown size={14} aria-hidden />
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          className="dc-menu sd-dates"
          align="start"
          sideOffset={6}
          collisionPadding={8}
          aria-label={filter.label}
          ref={panel}
        >
          <Period
            filter={filter}
            onChoose={(period) => {
              onChoose(period);
              setOpen(false);
            }}
          />
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

function Period({
  filter,
  onChoose,
}: {
  filter: FilterView;
  onChoose: (period: { from: string; to: string }) => void;
}) {
  const id = useId();
  const [from, setFrom] = useState(filter.value);
  const [to, setTo] = useState(filter.to ?? '');
  const offered = presets(filter.span, today());
  const wrong = from && to && from > to ? 'The first day is after the last.' : null;
  return (
    <>
      <div className="sd-presets">
        {offered.map(({ name, ...period }) => (
          <button
            key={name}
            type="button"
            className="dc-menu-item"
            aria-pressed={period.from === filter.value && period.to === (filter.to ?? '')}
            onClick={() => onChoose(period)}
          >
            {name}
          </button>
        ))}
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (!wrong) onChoose({ from, to });
        }}
      >
        <label htmlFor={`${id}from`}>From</label>
        <input
          id={`${id}from`}
          type="date"
          value={from}
          onChange={(e) => setFrom(e.target.value)}
        />
        <label htmlFor={`${id}to`}>To</label>
        <input
          id={`${id}to`}
          type="date"
          value={to}
          aria-invalid={!!wrong}
          aria-describedby={wrong ? `${id}wrong` : undefined}
          onChange={(e) => setTo(e.target.value)}
        />
        <Month
          from={from}
          to={to}
          today={today()}
          onChange={(period) => {
            setFrom(period.from);
            setTo(period.to);
          }}
        />
        {wrong && (
          <p id={`${id}wrong`} className="sd-invalid">
            {wrong}
          </p>
        )}
        <Button type="submit" variant="primary" size="sm" disabled={!!wrong}>
          Apply
        </Button>
      </form>
    </>
  );
}
