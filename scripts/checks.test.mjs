// Which checks CI runs, and that ci.yml runs each of them in the same way.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { CHECKS, LABEL, counts, keysOf, plan } from './checks.mjs';

const all = Object.keys(CHECKS);
const slow = all.filter((name) => CHECKS[name].slow);
const none = new Set();
const workflow = (name) =>
  readFileSync(join(import.meta.dirname, '../.github/workflows', name), 'utf8');

/** The checks whose key is another once this file changes. */
function touchedBy(path) {
  const before = keysOf(`100644 blob aaa\t${path}\n100644 blob ccc\tother.txt\n`);
  const after = keysOf(`100644 blob bbb\t${path}\n100644 blob ccc\tother.txt\n`);
  return all.filter((name) => before[name] !== after[name]);
}

test('the slow checks wait for the label', () => {
  const now = { event: 'pull_request', passed: none };
  assert.deepEqual(plan({ ...now, labels: ['bug'] }), { run: ['web'], waiting: slow });
  assert.deepEqual(plan({ ...now, labels: [LABEL] }), { run: all, waiting: [] });
});

test('what passed before neither runs nor waits', () => {
  const now = { event: 'pull_request', labels: [] };
  assert.deepEqual(plan({ ...now, passed: new Set(all) }), { run: [], waiting: [] });
  const rest = plan({ event: 'push', labels: [], passed: new Set(['web', 'rust']) });
  assert.deepEqual(rest, { run: all.filter((n) => n !== 'web' && n !== 'rust'), waiting: [] });
});

test('started by hand, everything runs', () => {
  const byHand = plan({ event: 'workflow_dispatch', labels: [], passed: new Set(all) });
  assert.deepEqual(byHand, { run: all, waiting: [] });
});

test('a change counts for the checks that read the file', () => {
  assert.deepEqual(touchedBy('docs/KITS.md'), ['web']);
  assert.deepEqual(touchedBy('docs/FORMAT.md'), ['web', 'rust']);
  assert.deepEqual(touchedBy('README.md'), ['web', 'engine']);
  assert.deepEqual(touchedBy('canvas/src/links.ts'), ['web', 'e2e', 'engine']);
  assert.deepEqual(touchedBy('conformance/REPORT.md'), ['web', 'rust', 'e2e', 'conformance']);
  assert.deepEqual(
    touchedBy('crates/sheet-model/src/lib.rs'),
    all.filter((name) => name !== 'package'),
  );
  assert.deepEqual(touchedBy('hooks/hooks.json'), ['web', 'rust', 'engine', 'package']);
  assert.deepEqual(
    touchedBy('Cargo.lock'),
    all.filter((name) => name !== 'conformance' && name !== 'package'),
  );
  assert.deepEqual(
    touchedBy('.github/workflows/ci.yml'),
    all.filter((n) => n !== 'package'),
  );
});

test('every check has its job, its mark and its place in the last check', () => {
  const ci = workflow('ci.yml');
  for (const name of all) {
    const from = ci.indexOf(`\n  ${name}:\n`);
    assert.ok(from > 0, `ci.yml has no job ${name}`);
    const job = ci.slice(from).split(/\n\n(?= {2}\w)/)[0];
    assert.ok(job.includes(`if: contains(fromJSON(needs.plan.outputs.run), '${name}')`), name);
    const mark = `passed-${name}-\${{ fromJSON(needs.plan.outputs.keys).${name} }}`;
    assert.ok(job.includes(mark), `${name} leaves no mark`);
  }
  assert.ok(ci.includes(`needs: [plan, ${all.join(', ')}]`), 'the last check needs every check');
  assert.ok(ci.includes(`"${LABEL}"`), 'the last check names the label');
});

test('only a mark that a branch of this repository left counts', () => {
  const mark = (head, more = {}) => ({
    name: 'passed-web-1',
    expired: false,
    workflow_run: { repository_id: 1, head_repository_id: head },
    ...more,
  });
  assert.ok(counts(mark(1), 'passed-web-1'));
  assert.ok(!counts(mark(2), 'passed-web-1'), 'it is from a fork');
  assert.ok(!counts(mark(1, { workflow_run: null }), 'passed-web-1'));
  assert.ok(!counts(mark(1, { expired: true }), 'passed-web-1'));
  assert.ok(!counts(mark(1), 'passed-web-2'));
});
