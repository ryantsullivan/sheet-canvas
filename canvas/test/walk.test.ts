import { describe, expect, it } from 'vitest';
import { litWords, placeCard, spoken, type Box, type WalkStop } from '../src/walk';

const area: Box = { x: 0, y: 100, width: 1000, height: 600 };
const size = { width: 320, height: 160 };
const box = (x: number, y: number, width: number, height: number): Box => ({ x, y, width, height });

describe('where the card goes', () => {
  it('is under what is lit, or where there is room', () => {
    expect(placeCard([box(100, 200, 200, 40)], area, size)).toEqual({ x: 100, y: 252 });
    // At the foot of the sheet it is beside it.
    expect(placeCard([box(100, 600, 200, 40)], area, size)).toEqual({ x: 312, y: 528 });
    // At the right edge it moves in.
    expect(placeCard([box(900, 200, 90, 40)], area, size)).toEqual({ x: 668, y: 252 });
    // Over a wide range at the foot.
    expect(placeCard([box(0, 600, 1000, 90)], area, size)).toEqual({ x: 12, y: 428 });
    expect(placeCard([box(500, 100, 490, 600)], area, size)).toEqual({ x: 168, y: 112 });
  });
  it('stays clear of everything that is lit', () => {
    const lit = [box(100, 200, 100, 40), box(100, 400, 300, 40)];
    expect(placeCard(lit, area, size)).toEqual({ x: 100, y: 452 });
  });
  it('covers as little as it can where nothing is free', () => {
    expect(placeCard([box(0, 100, 1000, 600)], area, size)).toEqual({ x: 668, y: 528 });
    expect(placeCard([box(200, 150, 800, 550)], area, size)).toEqual({ x: 12, y: 112 });
  });
  it('is in the corner with nothing lit, and in sight where there is no room at all', () => {
    expect(placeCard([], area, size)).toEqual({ x: 668, y: 528 });
    expect(placeCard([], box(0, 0, 200, 100), size)).toEqual({ x: 12, y: 12 });
  });
});

it('says a stop in words', () => {
  const stop: WalkStop = {
    lit: [{ label: 'Plan!B2', range: { top: 2, left: 2, bottom: 2, right: 2 } }],
    say: [
      'It leaves ',
      { words: 'a profit', address: 'Plan!B2', value: '$5' },
      ' from ',
      { words: 'all', address: 'Plan!A1:B2', value: null },
      '.',
    ],
  };
  expect(spoken(stop)).toBe('It leaves a profit $5 from all.');
  expect(litWords(stop)).toBe('Plan!B2');
  expect(litWords({ ...stop, lit: [...stop.lit, ...stop.lit] })).toBe('Plan!B2 and 1 more');
  expect(litWords({ ...stop, lit: [] })).toBe('');
});
