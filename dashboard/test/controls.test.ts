import { describe, expect, it } from 'vitest';
import { back, snapped, stepped } from '../src/Controls';
import type { ControlView } from '../src/model';

const knob = (number: number, more: Partial<ControlView> = {}): ControlView => ({
  cell: 'Plan!B2',
  label: 'Price',
  control: 'number',
  value: String(number),
  number,
  changed: false,
  ...more,
});

describe('the controls', () => {
  it('step without what binary fractions leave behind', () => {
    const share = { min: 0, max: 1, step: 0.1 };
    expect(stepped(knob(0.2, share), 1)).toBe(0.3);
    expect(stepped(knob(0.7, share), 1)).toBe(0.8);
    expect(stepped(knob(0.3, share), -1)).toBe(0.2);
  });

  it('go to the next whole step, counted from the lowest value', () => {
    expect(stepped(knob(12, { min: 5, step: 5 }), 1)).toBe(15);
    expect(stepped(knob(12, { min: 5, step: 5 }), -1)).toBe(10);
    expect(stepped(knob(-7, { step: 5 }), -1)).toBe(-10);
  });

  it('stay within the limits, and reach a highest value between two steps', () => {
    expect(stepped(knob(9, { min: 0, max: 10, step: 3 }), 1)).toBe(10);
    expect(stepped(knob(10, { min: 0, max: 10, step: 3 }), 1)).toBe(10);
    expect(stepped(knob(10, { min: 0, max: 10, step: 3 }), -1)).toBe(9);
    expect(stepped(knob(0, { min: 0, max: 10, step: 3 }), -1)).toBe(0);
  });

  it('snap a slider to a step, or to a highest value that is between two', () => {
    const uneven = knob(0, { min: 0, max: 10, step: 3 });
    expect([4, 5, 9.4, 9.6, 10].map((at) => snapped(uneven, at))).toEqual([3, 6, 9, 10, 10]);
    expect(snapped(knob(0, { min: 0, max: 0.35, step: 0.1 }), 0.31)).toBe(0.3);
    expect(stepped(uneven, 10)).toBe(10);
  });

  it('only put back what was changed', () => {
    const moved = knob(3, { cell: 'Plan!B3', changed: true });
    expect(back([knob(1), moved])).toEqual([{ filter: 'Plan!B3', value: null }]);
  });
});
