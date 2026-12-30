import { readFileSync } from 'node:fs';
import { expect, test } from 'vitest';
import { AI as IN_CHECK } from '../plugin/bar-check.mjs';
import { AI, AI_COMMANDS, AI_TAG, THE_AI, aiName, aiTags, asksAi, authorName } from '../src/ai';

const read = (path: string) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');

test('the engine, the page and the check of the bar have one name for the AI', () => {
  const engine = read('engine/crates/canvas-engine/src/ai.rs');
  expect(engine).toContain(`pub const AI: &str = "${AI}";`);
  expect(engine).toContain(`pub const THE_AI: &str = "${THE_AI}";`);
  expect(engine).toContain(`["${AI_TAG}", "@claude"]`);
  expect(IN_CHECK).toBe(AI);
  expect(read('plugin/bar-check.mjs')).toContain(`'${AI_COMMANDS.undo}'`);
});

test('its tag is a word of its own, and the one of older files goes on working', () => {
  for (const asks of [
    '@ai',
    'Nice, @AI.',
    '(@ai)',
    '@claude',
    'Nice, @Claude.',
    '@ai. Shorter?',
    '@ai - shorter',
    'Ada/@ai',
  ])
    expect(asksAi(asks), asks).toBe(true);
  for (const not of [
    'me@ai.example',
    '@aide',
    'ai',
    '@claudette',
    'é@ai',
    '@ai_team',
    '@ai/kit',
    '@ai-kit',
    '@ai.example',
    '@claude/kit',
  ])
    expect(asksAi(not), not).toBe(false);
  expect('@ai/kit, @ai and @claude'.match(aiTags())).toEqual(['@ai', '@claude']);
});

test('what it made shows its name of today, and a person called Claude keeps theirs', () => {
  expect(aiName('Claude')).toBe(AI);
  expect(aiName()).toBe(AI);
  expect(authorName({ name: 'Claude', kind: 'claude' })).toBe(AI);
  expect(authorName({ name: 'Claude', kind: 'person' })).toBe('Claude');
});
