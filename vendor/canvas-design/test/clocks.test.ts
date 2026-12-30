// How films follow the scene while it plays. A film here is only what the clocks touch of one.
import { expect, test } from 'vitest';
import { Clocks } from '../src/motion/clocks';

function film(data: Record<string, string>) {
  const heard = new Set<() => void>();
  let now = 0;
  const jumps: number[] = [];
  return {
    jumps,
    dataset: data,
    duration: 60,
    loop: false,
    paused: true,
    ended: false,
    seeking: false,
    get currentTime() {
      return now;
    },
    set currentTime(to: number) {
      now = to;
      jumps.push(to);
      this.seeking = true;
    },
    /** It goes on by itself. */
    goTo(to: number) {
      now = to;
    },
    arrive() {
      this.seeking = false;
      for (const tell of heard) tell();
      heard.clear();
    },
    addEventListener: (_: string, tell: () => void) => heard.add(tell),
    play() {
      this.paused = false;
      return Promise.resolve();
    },
    pause() {
      this.paused = true;
    },
  };
}

function clocksOf(it: ReturnType<typeof film>) {
  const svg = {
    addEventListener() {},
    querySelectorAll: (what: string) => (what === 'video' ? [it] : []),
  };
  const clocks = new Clocks(svg as unknown as SVGSVGElement);
  return (time: number, at: string, running = true) => {
    it.dataset.time = at;
    clocks.set(time, running);
  };
}

test('a film that waited starts without a jump', () => {
  const it = film({ waits: '' });
  const set = clocksOf(it);
  set(1.9, '4');
  it.arrive();
  expect(it.jumps).toEqual([4]);
  delete it.dataset.waits;
  set(2.01, '4.011');
  expect(it.jumps).toEqual([4]);
  expect(it.paused).toBe(false);
  // Paused, it shows the exact moment.
  set(2.01, '4.011', false);
  expect(it.jumps).toEqual([4, 4.011]);
});

test('a slow jump ends before the next one, and a cut does not wait', () => {
  const it = film({});
  const set = clocksOf(it);
  set(0, '3');
  for (const t of [0.1, 0.2, 0.3]) set(t, String(3 + t));
  expect(it.jumps).toEqual([3]);
  it.arrive();
  // It is behind, so it jumps once more, to where the scene will be or a little before.
  set(0.4, '3.4');
  expect(it.jumps).toHaveLength(2);
  expect(it.jumps[1]).toBeGreaterThanOrEqual(3.4);
  set(0.5, '8');
  expect(it.jumps.at(-1)).toBe(8);
  // Nor does going back in the scene, which keeps the film at the same distance from it.
  set(0.2, '7.7');
  expect(it.jumps.at(-1)).toBe(7.7);
});

test('a film that is ahead waits for the scene', () => {
  const it = film({});
  const set = clocksOf(it);
  set(0, '3');
  it.arrive();
  it.goTo(3.5);
  set(0.1, '3.1');
  expect([it.paused, it.jumps]).toEqual([true, [3]]);
  set(0.45, '3.45');
  expect(it.paused).toBe(true);
  set(0.5, '3.5');
  expect([it.paused, it.jumps]).toEqual([false, [3]]);
});
