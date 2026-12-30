import { parseHTML } from 'linkedom';
import { Component, createElement as h, useEffect, useState, type ComponentType } from 'react';
import { flushSync } from 'react-dom';
import { createRoot } from 'react-dom/client';
import { expect, test, vi } from 'vitest';
import schema from '../src/motion/timeline.v1.schema.json';
import {
  EASES,
  PRESETS,
  eased,
  frameCount,
  frameTime,
  pieceAt,
  playScene,
  poseAt,
  valueAt,
  viewAt,
  type Ruler,
  type SceneInput,
  type Timeline,
} from '../src/motion';
import { dashesOf, drawnPart } from '../src/motion/dashes';
import { around, matrixOf, originOf, pointOf, written } from '../src/motion/matrix';
import { Film, at, random, useKeyframes, useTime, useValue } from '../src/motion/scene';

/** Every element is 100 by 50 at 10, 20, and every line is 200 long. */
const ruler: Ruler = {
  boxes: (elements) => elements.map(() => ({ x: 10, y: 20, width: 100, height: 50 })),
  lengths: (shapes) => shapes.map(() => 200),
  plain: true,
};

const size = { width: 1000, height: 500 };

function play(Scene: ComponentType, tracks: Timeline['tracks'], more: Partial<SceneInput> = {}) {
  const { document, window } = parseHTML('<html><body><div></div></body></html>');
  vi.stubGlobal('window', window);
  // The small DOM has no films.
  Object.assign(window.HTMLElement.prototype, { pause() {}, currentTime: 0 });
  const timeline: Timeline = { version: 1, tracks, ...more.timeline };
  const player = playScene(document.querySelector('div')!, {
    Scene,
    width: 1000,
    height: 500,
    length: 8,
    ruler,
    ...more,
    timeline,
  });
  const it = (id = 'it') => player.svg.querySelector(`[data-dc-id="${id}"]`)!;
  return { ...player, it };
}

const Box = () => h('rect', { 'data-dc-id': 'it', width: 100, height: 50 });

test('frames of 30 and 60 a second meet the same moments', () => {
  for (const second of [0, 0.1, 2.4, 59.7]) {
    const [thirty, sixty] = [Math.round(second * 30), Math.round(second * 60)];
    expect(frameTime(thirty, 30)).toBe(frameTime(sixty, 60));
    expect(frameTime(thirty, 30)).toBe(second);
  }
  expect(frameCount(40, 30)).toBe(1200);
  expect(frameCount(0.1 + 0.2, 30)).toBe(9);
});

test('eases start at 0, end at 1 and hold to the end', () => {
  for (const name of Object.keys(EASES)) {
    expect([eased(name, 0), eased(name, 1)]).toEqual([0, 1]);
  }
  expect(eased('linear', 0.3)).toBeCloseTo(0.3, 6);
  expect(eased('out', 0.5)).toBeGreaterThan(0.8);
  expect(eased('back', 0.7)).toBeGreaterThan(1);
  expect(eased('hold', 0.999)).toBe(0);
  expect(eased('brand', 0.5, { brand: 'hold' })).toBe(0);
});

test('keyframes hold their ends and mix numbers and colours', () => {
  const keys = [
    [1, 0],
    [2, 100, 'linear'],
    [3, 7, 'hold'],
  ] as const;
  expect([0, 1, 1.5, 2, 2.9, 3, 9].map((t) => valueAt(keys, t))).toEqual([
    0, 0, 50, 100, 100, 7, 7,
  ]);
  const colours = [
    [0, '#000'],
    [1, '#ff8000', 'linear'],
  ] as const;
  expect(valueAt(colours, 0.5)).toBe('#804000');
  expect(
    at(
      [
        [0, 'before'],
        [1, 'after'],
      ],
      0.9,
    ),
  ).toBe('before');
});

test('an element is there from its entrance to the end of its exit', () => {
  const track = { enter: { at: 1, dur: 0.5 }, exit: { at: 3, dur: 0.5 } };
  const there = (time: number) => !poseAt(track, time, 500).hidden;
  expect([0.99, 1, 2, 3.4, 3.5].map(there)).toEqual([false, true, true, true, false]);
  expect([1, 1.5, 3, 3.499].map((t) => poseAt(track, t, 500).opacity.toFixed(1))).toEqual([
    '0.0',
    '1.0',
    '1.0',
    '0.0',
  ]);
});

test('an entrance adds to keyframes, and copies start one after the other', () => {
  const track = {
    enter: { at: 0, dur: 1, preset: 'rise', ease: 'linear', stagger: 0.5 },
    y: [[0, 30]],
  } as const;
  expect(poseAt(track, 0.5, 500).y).toBeCloseTo(40);
  expect(poseAt(track, 1, 500).y).toBeCloseTo(30);
  expect(poseAt(track, 0.5, 500, {}, 1).y).toBeCloseTo(50);
  expect(poseAt(track, 0.4, 500, {}, 1).hidden).toBe(true);
});

test('a kit adds presets and eases', () => {
  const kit = { presets: { unfold: { enter: { rotate: 90 }, exit: {}, ease: 'linear' } } };
  const track = { enter: { at: 0, dur: 1, preset: 'unfold' } };
  expect(poseAt(track, 0.5, 500, kit).rotate).toBeCloseTo(45);
});

test('the engine and the page know the same names', async () => {
  const { readFile } = await import('node:fs/promises');
  // From this file, since a plugin that vendors this repo runs its tests from another folder.
  const file = new URL('../engine/crates/canvas-motion/src/check.rs', import.meta.url);
  const source = await readFile(file, 'utf8');
  const names = (list: string) =>
    new RegExp(`pub const ${list}[^=]*=\\s*\\[([^\\]]*)\\]`)
      .exec(source)![1]!
      .match(/[\w-]+/g)!
      .sort();
  expect(names('EASES')).toEqual(Object.keys(EASES).sort());
  expect(names('PRESETS')).toEqual(Object.keys(PRESETS).sort());
  const moves = Object.keys(schema.$defs.track.properties);
  expect(names('PROPERTIES')).toEqual(
    moves.filter((name) => !/enter|exit|origin|film/.test(name)).sort(),
  );
});

test('moves an element and puts it back', () => {
  const Moved = () =>
    h('g', { 'data-dc-id': 'it', transform: 'translate(5 5)', style: { opacity: 0.5 } });
  const { it, seek } = play(Moved, {
    it: {
      x: [
        [0, 0],
        [1, 100, 'linear'],
      ],
      opacity: [
        [0, 1],
        [1, 0, 'linear'],
      ],
    },
  });
  const drawn = it().outerHTML;
  seek(0.5);
  expect(it().getAttribute('transform')).toBe('translate(50 0) translate(5 5)');
  expect(it().getAttribute('style')).toContain('opacity: 0.25');
  seek(0);
  expect(it().outerHTML).toBe(drawn);
});

test('turns and scales around the origin of the box', () => {
  const { it, seek } = play(Box, {
    it: {
      scale: [
        [0, 1],
        [1, 2],
      ],
      rotate: [
        [0, 0],
        [1, 90],
      ],
      origin: [0, 1],
    },
  });
  seek(1);
  expect(it().getAttribute('transform')).toBe(
    'translate(10 70) rotate(90) scale(2 2) translate(-10 -70)',
  );
});

test('lines draw themselves, and an arrow comes when its line is there', () => {
  const Line = () =>
    h('g', { 'data-dc-id': 'it' }, h('path', { d: 'M0 0H200', markerEnd: 'url(#arrow)' }));
  const { it, seek } = play(Line, {
    it: { enter: { at: 0, dur: 1, preset: 'draw', ease: 'linear' } },
  });
  const style = () => it().firstElementChild!.getAttribute('style');
  expect(style()).toContain('stroke: none');
  seek(0.25);
  expect(style()).toBe('marker-end: none; stroke-dasharray: 50 201');
  seek(1);
  expect(style()).toBe(null);
});

test('the camera moves the scene, and not what is fixed', () => {
  const Two = () => h('g', null, h(Box), h('text', { 'data-fixed': true }, 'Caption'));
  const { svg, seek } = play(
    Two,
    {},
    {
      timeline: {
        version: 1,
        camera: {
          zoom: [
            [0, 1],
            [1, 2],
          ],
          x: [
            [0, 500],
            [1, 300],
          ],
        },
      },
    },
  );
  seek(1);
  expect(svg.firstElementChild!.getAttribute('transform')).toBe(
    'translate(500 250) scale(2) translate(-300 -250)',
  );
  expect(svg.querySelector('[data-fixed]')!.getAttribute('transform')).toBe(
    'translate(300 250) scale(0.5) translate(-500 -250)',
  );
});

test('a scene draws again only when it reads the time', () => {
  const still = vi.fn();
  const Still = () => (still(), h(Box));
  const Count = () => {
    const value = useValue('it', '--days', 0);
    return h('text', { 'data-dc-id': 'it' }, `${Math.round(value)} at ${useTime()}`);
  };
  const { it, seek } = play(() => h('g', null, h(Still), h(Count)), {
    it: {
      '--days': [
        [0, 10],
        [1, 20, 'linear'],
      ],
    },
  });
  seek(0.5);
  expect(it().parentElement!.querySelector('text')!.textContent).toBe('15 at 0.5');
  expect(still).toHaveBeenCalledTimes(1);
});

test('takes another timeline, and says which tracks move nothing', () => {
  const { it, setTimeline, missing } = play(Box, { gone: { x: [[0, 1]] } });
  expect(missing()).toEqual(['gone']);
  setTimeline({ version: 1, tracks: { it: { x: [[0, 9]] } } });
  expect(missing()).toEqual([]);
  expect(it().getAttribute('transform')).toBe('translate(9 0)');
});

test('lets the scene be read with nothing moved or hidden', () => {
  const tracks = { it: { x: [[0, 9]], enter: { preset: 'fade', at: 2, dur: 1 } } } as const;
  const { it, seek, unposed } = play(Box, tracks as never);
  const seen = () => [it().getAttribute('transform'), (it() as SVGElement).style.display];
  seek(1);
  expect(seen()[1]).toBe('none');
  expect(unposed(seen)).toEqual([null, '']);
  expect(seen()[1]).toBe('none');
  seek(4);
  expect(seen()).toEqual(['translate(9 0)', '']);
});

test('says what a scene throws', () => {
  const onError = vi.fn();
  const Broken = () => {
    throw new Error('No rows.');
  };
  play(Broken, {}, { onError });
  expect(onError.mock.calls[0]![0].message).toBe('No rows.');
});

test('random numbers are the same for a seed', () => {
  const three = (seed: number) => Array.from({ length: 3 }, random(seed));
  expect(three(1)).toEqual(three(1));
  expect(three(1)).not.toEqual(three(2));
  expect(three(1).every((n) => n >= 0 && n < 1)).toBe(true);
});

test('says what a scene throws to the one who plays it, unless the scene deals with it', () => {
  const Broken = () => {
    throw new Error('No rows.');
  };
  const { document } = parseHTML('<html><body></body></html>');
  const input: SceneInput = {
    Scene: Broken,
    timeline: { version: 1 },
    width: 10,
    height: 10,
    length: 1,
    ruler,
  };
  expect(() => playScene(document.body, input)).toThrow('No rows.');
  expect(document.body.innerHTML).toBe('');

  class Safe extends Component {
    override state = { broken: false };
    static getDerivedStateFromError = () => ({ broken: true });
    override render = () => (this.state.broken ? h(Box) : h(Broken));
  }
  const onError = vi.fn();
  expect(play(Safe, {}, { onError }).it()).toBeTruthy();
  expect(onError).not.toHaveBeenCalled();
});

test('a text changes at its time, however its ease gets there', () => {
  const keys = [
    [0, 'before'],
    [2, 'after', 'back'],
  ] as const;
  expect([1, 1.9, 2].map((time) => valueAt(keys, time))).toEqual(['before', 'before', 'after']);
});

test('the camera never turns the scene over', () => {
  const camera = {
    zoom: [
      [0, 4],
      [1, 0.2, 'back'],
    ],
  } as const;
  const zooms = Array.from({ length: 21 }, (_, i) => viewAt(camera, i / 20, size).zoom);
  expect(Math.min(...zooms)).toBe(0.01);
});

test('a scene reads keyframes of its own with the eases of its kit', () => {
  const Own = () =>
    h(
      'text',
      { 'data-dc-id': 'it' },
      useKeyframes([
        [0, 1],
        [1, 2, 'brand'],
      ]),
    );
  const { it, seek } = play(Own, {}, { kit: { eases: { brand: 'hold' } } });
  seek(0.9);
  expect(it().textContent).toBe('1');
});

test('reads the transforms of a style', () => {
  const whole = [1000, 500] as const;
  const read = (text: string) => {
    const matrix = matrixOf(text, whole);
    return matrix && written(matrix);
  };
  expect(read('translate(100px, 10%) scale(2)')).toBe('matrix(2, 0, 0, 2, 100, 50)');
  expect(read('translate(5 6) rotate(90)')).toBe('matrix(0, 1, -1, 0, 5, 6)');
  expect(read('rotate(0.25turn) translateX(10px)')).toBe('matrix(0, 1, -1, 0, 0, 10)');
  expect(read('rotate(180 10 20)')).toBe('matrix(-1, 0, 0, -1, 20, 40)');
  expect(read('none')).toBe('matrix(1, 0, 0, 1, 0, 0)');
  expect(['perspective(10px)', 'translate(1em)', 'rotate(', 'var(--x)'].map(read)).toEqual(
    Array(4).fill(null),
  );
  const half = matrixOf('scale(0.5)', whole)!;
  expect(written(around(half, pointOf('center', whole)!))).toBe('matrix(0.5, 0, 0, 0.5, 250, 125)');
  expect(written(around(half, pointOf('top left', whole)!))).toBe('matrix(0.5, 0, 0, 0.5, 0, 0)');
});

test('moves an element that has its transform in a style, and puts it back', () => {
  const Styled = () =>
    h('g', { 'data-dc-id': 'it', style: { transform: 'translate(100px, 50px) scale(2)' } });
  const { it, seek } = play(Styled, {
    it: {
      x: [
        [0, 0],
        [1, 30],
      ],
    },
  });
  seek(1);
  expect(it().getAttribute('style')).toContain('transform: matrix(2, 0, 0, 2, 130, 50)');
  seek(0);
  expect(it().getAttribute('style')).toContain('transform: matrix(2, 0, 0, 2, 100, 50)');
});

test('a look of its own stays under that of the track', () => {
  const Own = () => h('rect', { 'data-dc-id': 'it', filter: 'url(#shadow)', opacity: '50%' });
  const { it } = play(Own, { it: { blur: [[0, 8]], opacity: [[0, 0.5]] } });
  expect(it().getAttribute('style')).toBe('opacity: 0.25; filter: url(#shadow) blur(8px)');
});

test('HTML turns around its own point and moves around that of the track', () => {
  const Html = () =>
    h(
      'foreignObject',
      null,
      h('div', {
        xmlns: 'http://www.w3.org/1999/xhtml',
        'data-dc-id': 'it',
        style: { transform: 'rotate(-90deg)', transformOrigin: '0 0' },
      }),
    );
  const { it, seek } = play(Html, {
    it: {
      enter: { at: 0, dur: 1 },
      scale: [
        [0, 1],
        [2, 2],
      ],
    },
  });
  // A fade changes nothing about where it is.
  expect(it().getAttribute('style')).not.toContain('calc');
  seek(2);
  const style = it().getAttribute('style')!;
  expect(style).toContain('translate(0px, 0px) rotate(-90deg) translate(calc(-1 * 0px)');
  expect(style).toContain('translate(50%, 50%) rotate(0deg) scale(2, 2)');
});

test('a line draws itself with its own dashes and units', () => {
  const part = (...given: Parameters<typeof drawnPart>) => {
    const { pattern, offset } = drawnPart(...given);
    return [...pattern, offset || 0];
  };
  expect(part(50, 200, null, 0)).toEqual([50, 201, 0]);
  expect(part(20, 200, [8, 6], 0)).toEqual([8, 6, 6, 201, 0]);
  expect(part(12, 200, [8, 6], 0)).toEqual([8, 4 + 201, 0]);
  // It starts in the gap.
  expect(part(10, 200, [8, 6], 10)).toEqual([6, 201, -4]);
  expect(part(10, 200, [8, 6], -6)).toEqual([4, 201, -6]);
  // Dots.
  expect(part(15, 200, [0, 10], 0)).toEqual([0, 10, 0, 5 + 201, 0]);
  expect(part(10, 200, [8, 6], 8)).toEqual([4, 201, -6]);
  expect(part(3, 200, [8, 6], 10)).toEqual([0, 201, 0]);
  expect(part(1000, 1e6, [0.01, 0.01], 0)).toEqual([1000, 1e6 + 1, 0]);
  expect([dashesOf('5', 2), dashesOf('none', 1), dashesOf('0 0', 1), dashesOf('5%', 1)]).toEqual([
    [10, 10],
    null,
    null,
    null,
  ]);

  const Line = () => h('path', { 'data-dc-id': 'it', pathLength: 1, strokeDasharray: '0.1 0.1' });
  const { it, seek } = play(Line, { it: { draw: [[0, 0.25]], stroke: [[0, '#336699']] } });
  expect(it().hasAttribute('pathLength')).toBe(false);
  expect(it().getAttribute('style')).toContain('stroke-dasharray: 20 20 10 201');
  seek(0);
  expect(it().getAttribute('stroke-dasharray')).toBe('0.1 0.1');
});

test('a line that is not there yet does not show for the colour of its own track', () => {
  const Chart = () => h('g', { 'data-dc-id': 'it' }, h('path', { 'data-dc-id': 'line' }));
  const { it } = play(Chart, {
    it: { enter: { at: 0, dur: 1, preset: 'draw' } },
    line: { stroke: [[0, '#336699']] },
  });
  expect(it('line').getAttribute('style')).toMatch(/stroke: none$/);
});

test('an own point to turn around does not change where a track moves', () => {
  const Own = () =>
    h('g', {
      'data-dc-id': 'it',
      style: { transform: 'translate(2em, 0)', transformOrigin: 'left' },
    });
  const { it } = play(Own, { it: { x: [[0, 30]], rotate: [[0, 90]], origin: [0, 0] } });
  // Only a browser knows how long an `em` is, so its own words stay.
  expect(it().getAttribute('style')).toMatch(
    /transform: matrix\(.*\) translate\(2em, 0\) matrix\(/,
  );

  const Point = () =>
    h('rect', { 'data-dc-id': 'it', transform: 'scale(2)', style: { transformOrigin: 'center' } });
  expect(
    play(Point, { it: { x: [[0, 30]] } })
      .it()
      .getAttribute('style'),
  ).toContain(
    'transform: matrix(2, 0, 0, 2, -470, -250); transform-origin: 0 0; transform-box: view-box',
  );
});

test('shows what a scene adds once it is there', () => {
  const Late = () => {
    const [ready, setReady] = useState(false);
    useEffect(() => setReady(true), []);
    return ready ? h(Box) : null;
  };
  const { it, missing } = play(Late, { it: { x: [[0, 9]] } });
  expect(missing()).toEqual([]);
  expect(it().getAttribute('transform')).toBe('translate(9 0)');
});

test('keeps what the scene draws when it is moved from an effect of the page', async () => {
  const Wide = () =>
    h('rect', { 'data-dc-id': 'it', style: { width: useValue('it', '--wide', 0) } });
  const played = play(Wide, {
    it: {
      '--wide': [
        [0, 10],
        [1, 20],
      ],
      opacity: [[0, 0.5]],
    },
  });
  const { document } = parseHTML('<html><body></body></html>');
  const Page = () => {
    useEffect(() => played.seek(1), []);
    return null;
  };
  const root = createRoot(document.body);
  vi.spyOn(console, 'error').mockImplementation(() => {});
  flushSync(() => root.render(h(Page)));
  await vi.waitFor(() => expect(played.it().getAttribute('style')).toMatch(/width: ?20px/));
  expect(played.it().getAttribute('style')).toContain('opacity: 0.5');
});

test('a point to turn around that only a browser can work out', () => {
  expect(originOf('')).toEqual(['50%', '50%']);
  const Own = () =>
    h('g', { 'data-dc-id': 'it', transform: 'scale(2)', style: { transformOrigin: '1em 0' } });
  const { it } = play(Own, { it: { x: [[0, 30]] } });
  expect(it().getAttribute('style')).toMatch(/matrix\(.*30, 0\) matrix\(2, 0, 0, 2, 0, 0\) matrix/);
});

test('a page leaves what no track moves as it is', () => {
  const Icon = () =>
    h(
      'svg',
      { viewBox: '0 0 24 24' },
      h('path', {
        'data-dc-id': 'it',
        style: { transform: 'rotate(90deg)', transformOrigin: 'center' },
      }),
    );
  const page = { ...ruler, plain: false };
  const { it } = play(Icon, {}, { ruler: page });
  expect(it().getAttribute('style')).not.toContain('matrix');
  const moved = play(Icon, { it: { x: [[0, 1]] } }, { ruler: page }).it();
  // Around the middle of the icon and not of the frame.
  expect(moved.getAttribute('style')).toContain('matrix(0, 1, -1, 0, 25, 0)');
});

test('what comes late has the time it comes at', async () => {
  let come = () => {};
  const Now = () => h('text', { 'data-dc-id': 'it' }, useTime());
  const Late = () => {
    const [there, setThere] = useState(false);
    come = () => setThere(true);
    return there ? h(Now) : null;
  };
  const { it, seek } = play(Late, {});
  seek(2);
  come();
  await vi.waitFor(() => expect(it()).toBeTruthy());
  seek(2);
  expect(it().textContent).toBe('2');
});

test('keeps what the scene changes on an element while it is moved', () => {
  const Own = () =>
    h('rect', { 'data-dc-id': 'it', transform: 'scale(2)', style: { fill: 'red' } });
  const { it, seek } = play(Own, { it: { x: [[0, 5]], opacity: [[0, 0.5]] } });
  const element = it() as SVGElement;
  element.setAttribute('transform', 'scale(3)');
  element.style.setProperty('fill', 'blue');
  seek(1);
  expect(element.getAttribute('transform')).toBe('translate(5 0) scale(3)');
  expect(element.style.getPropertyValue('fill')).toBe('blue');
  expect(element.style.getPropertyValue('opacity')).toBe('0.5');
});

const pieces = [
  { src: 'media/a.mp4', at: 1, in: 2, out: 4 },
  { src: 'media/b.mp4', at: 3, out: 1 },
  { src: 'media/a.mp4', at: 5, in: 7, out: 8 },
];

test('a film shows the piece whose time it is', () => {
  const [a, b] = pieces;
  expect(pieceAt(pieces, 0.9)).toBe(null);
  expect(pieceAt(pieces, 1)).toEqual({ piece: a, time: 2.001 });
  expect(pieceAt(pieces, 2.5)!.time).toBeCloseTo(3.501);
  // One ends where the next starts.
  expect(pieceAt(pieces, 3)).toEqual({ piece: b, time: 0.001 });
  expect(pieceAt(pieces, 4)).toBe(null);
  expect(pieceAt(undefined, 0)).toBe(null);
});

const Desk = () => h(Film, { 'data-dc-id': 'it', x: 10, width: 320, height: 180, fit: 'contain' });

test('a page has one player for each file, and the ones that wait are at their next moment', () => {
  const films = { address: (src: string) => `blob:${src}` };
  const scene = play(Desk, { it: { film: pieces } }, { films });
  const videos = () =>
    [...scene.it().querySelectorAll('video')].map((video) => [
      video.getAttribute('src'),
      Number(video.getAttribute('data-time')),
      video.hasAttribute('data-waits'),
    ]);
  scene.seek(3.5);
  expect(videos()).toEqual([
    ['blob:media/a.mp4', 7, true],
    ['blob:media/b.mp4', 0.501, false],
  ]);
  scene.seek(0);
  expect(videos().map((it) => it[2])).toEqual([true, true]);
  expect(scene.it().localName).toBe('foreignObject');
});

test('a film that fills its box shows the part that is asked for', () => {
  const films = { still: () => 'a.png', address: (src: string) => src };
  const Cropped = () => h(Film, { 'data-dc-id': 'it', width: 90, height: 180, align: 'end' });
  const it = { film: pieces };
  const drawn = play(Cropped, { it }, { films: { still: films.still } });
  drawn.seek(1);
  expect(drawn.it().getAttribute('preserveAspectRatio')).toBe('xMaxYMax slice');
  const played = play(Cropped, { it }, { films: { address: films.address } });
  played.seek(1);
  expect(played.it().querySelector('video')!.style.objectPosition).toBe('100% 100%');
});

test('what draws pictures is asked for the one of the moment', () => {
  const films = { still: (id: string, src: string, time: number) => `${id} ${src} ${time}` };
  const scene = play(Desk, { it: { film: pieces, x: [[0, 5]] } }, { films });
  scene.seek(1);
  expect(scene.it().getAttribute('href')).toBe('it media/a.mp4 2.001');
  expect(scene.it().getAttribute('preserveAspectRatio')).toBe('xMidYMid meet');
  expect(scene.it().getAttribute('transform')).toBe('translate(5 0)');
  scene.seek(4.5);
  expect(scene.it().localName).toBe('rect');
});
