import Ajv from 'ajv/dist/2020.js';
import { expect, test } from 'vitest';
import scene from '../src/motion/fixtures/scene.timeline.json';
import schema from '../src/motion/timeline.v1.schema.json';

const valid = new Ajv({ allErrors: true }).compile(schema);

test('the example timeline follows the schema', () => {
  expect(valid(scene), JSON.stringify(valid.errors)).toBe(true);
});

test('fields from a newer version are allowed', () => {
  expect(valid({ version: 1, tracks: { it: { media: { from: 2 } } }, markers: [] })).toBe(true);
});

test.each([
  ['no version', { tracks: {} }],
  ['another version', { version: 2 }],
  ['an entrance with no time', { version: 1, tracks: { it: { enter: { dur: 1 } } } }],
  ['a keyframe with no value', { version: 1, tracks: { it: { x: [[0]] } } }],
  ['a colour by name', { version: 1, tracks: { it: { fill: [[0, 'teal']] } } }],
  [
    'a piece of a film with no end',
    { version: 1, tracks: { it: { film: [{ src: 'media/a.mp4', at: 0 }] } } },
  ],
  ['a curve of three numbers', { version: 1, tracks: { it: { x: [[0, 1, [0, 0, 1]]] } } }],
])('%s is refused', (_, timeline) => {
  expect(valid(timeline)).toBe(false);
});
