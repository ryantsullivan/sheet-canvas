// @ts-check
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { formProblems, frontmatter, guards, passes } from './evals-check.mjs';
import { notKept, summarize, table } from './evals-scores.mjs';
import { answer } from './evals-stand-in.mjs';

const nothing = { calls: [], root: '/', before: new Set(), reply: '' };

test('reads the frontmatter that the cases use', () => {
  const { head, body } = frontmatter(
    "---\ntype: regex\nmax: 0\ntags: [a, b]\npattern: 'it''s \\d'\ntarget: { source: file, path: a/b.cells }\n---\n\nPASS\n",
  );
  assert.deepEqual(head, {
    type: 'regex',
    max: 0,
    tags: ['a', 'b'],
    pattern: "it's \\d",
    target: { source: 'file', path: 'a/b.cells' },
  });
  assert.equal(body, 'PASS');
});

test('grades calls and the reply, and leaves the rest to a model', () => {
  const calls = [{ tool: 'write', input: { at: 'Plan!B4' } }];
  const used = { name: 'x', type: 'tool_used', tool: 'write', input_match: 'B4' };
  assert.equal(passes(used, nothing), false);
  assert.equal(passes(used, { ...nothing, calls }), true);
  assert.equal(passes({ ...used, min: 0, max: 0 }, { ...nothing, calls }), false);
  const says = { name: 'x', type: 'regex', pattern: '95,126' };
  assert.equal(passes(says, { ...nothing, reply: 'It is $95,126.' }), true);
  assert.equal(passes({ ...says, match: 'not_contains' }, nothing), true);
  assert.equal(passes({ name: 'x', type: 'llm' }, nothing), null);
  assert.equal(passes({ ...used, tool: 'Skill' }, nothing), null);
});

test('finds graders that could never work', () => {
  assert.equal(formProblems({ name: 'x', type: 'tool_used', tool: 'gone' }, ['write']).length, 1);
  assert.equal(formProblems({ name: 'x', type: 'llm', criteria: 'Good?' }, []).length, 1);
  assert.ok(guards('keeps-the-formula') && !guards('gives-the-total'));
});

const result = {
  startedAt: '2027-01-05T10:00:00Z',
  claudeVersion: '2.2.0',
  costUsd: 1.234,
  durationSeconds: 130,
  aggregates: { overallScore: 0.75 },
  cases: [
    {
      name: 'explain',
      aggregates: { score: 0.75 },
      arms: {
        with: [
          { turns: 4, costUsd: 0.5, judgeCostUsd: 0.1, graders: [{ name: 'a', passed: false }] },
          { turns: 6, costUsd: 0.6, graders: [{ name: 'a', passed: true }] },
        ],
      },
    },
  ],
};

test('keeps the scores of a run without its texts', () => {
  const scores = summarize(result, 'model-a', { checked: 2, differ: ['one'] });
  assert.deepEqual(scores.cases.explain, {
    score: 0.75,
    runs: 2,
    turns: 5,
    usd: 1.2,
    missed: { a: 1 },
  });
  const other = { ...scores, model: 'model-b', cases: {}, exports: null };
  const lines = table([scores, other]).split('\n');
  assert.equal(lines[0], '| Task | model-a | model-b |');
  assert.equal(lines[2], '| explain | 75% |  |');
  assert.ok(lines.includes('| Exports that LibreOffice calculates the same | 1 of 2 |  |'));
});

test('keeps no scores of a run that says nothing of the model', () => {
  assert.equal(notKept(result, ['explain']), null);
  assert.match(notKept({ ...result, partial: true }, ['explain']) ?? '', /cut short/);
  assert.match(notKept(result, ['explain', 'export']) ?? '', /not every case/);
  /** @param {string} error @param {number} turns */
  const failed = (error, turns) => ({
    ...result,
    cases: [{ ...result.cases[0], arms: { with: [{ error, turns, graders: [] }] } }],
  });
  assert.match(notKept(failed('exit 1: Credit balance is too low', 1), []) ?? '', /broke off/);
  assert.match(notKept(failed('timed out after 600s', 0), []) ?? '', /broke off/);
  assert.equal(notKept(failed('exit 1: Reached maximum number of turns (30)', 31), []), null);
});

test('the stand-in follows a solution, with the version it was last given', () => {
  const all = [
    {
      name: 'a',
      prompt: 'Do it.',
      steps: /** @type {[string, unknown][]} */ ([['write', { version: '$version' }]]),
      reply: 'It is done.',
    },
  ];
  const messages = [{ role: 'user', content: 'Do it. {"version":"4f2a9c1e-17"}' }];
  const tools = [{ name: 'write' }];
  const step = answer({ messages, tools }, all, false);
  assert.deepEqual(step.input, { version: '4f2a9c1e-17' });
  const after = [...messages, { role: 'assistant', content: [step] }];
  assert.equal(answer({ messages: after, tools }, all, false).text, 'It is done.');
  assert.equal(answer({ messages, tools }, all, true).text, 'Done.');
  assert.equal(answer({ messages }, all, true).text, 'FAIL');
});
