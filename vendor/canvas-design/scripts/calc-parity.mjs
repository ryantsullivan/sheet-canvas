#!/usr/bin/env node
// Checks the calculation module as WebAssembly against the native build, answer by answer, through the
// loader the canvas pages use (src/calc).
//
//   cd engine
//   cargo build --release -p canvas-calc --example wire --target x86_64-unknown-linux-musl
//   cargo build --release -p canvas-calc-wasm --target wasm32-wasip1
//   node ../scripts/calc-parity.mjs
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const target = path.join(root, 'engine/target');
const native = path.join(target, 'x86_64-unknown-linux-musl/release/examples/wire');
const wasm = path.join(target, 'wasm32-wasip1/release/canvas_calc_wasm.wasm');
const { createCalc, CalcError } = await import(path.join(root, 'src/calc/index.ts'));

const { formulas, steps } = JSON.parse(
  readFileSync(path.join(root, 'test/fixtures/calc-parity.json'), 'utf8'),
);

/** @param {string} formula */
const alone = (formula, row) => [row, 1, { formula }];
// Formulas as large as they may be, and larger: the stack is smaller in a page.
const large = [250, 2700].flatMap((n) =>
  ['+', '*', '^', '&', '=', '<'].map((sign) => `=${Array(n).fill('1').join(sign)}`),
);
for (const open of ['(', '-(', 'ABS(', 'IF(1,']) {
  for (const n of [60, 1000]) large.push(`=${open.repeat(n)}1${')'.repeat(n)}`);
}
// Formulas checked against Excel, over data of their own.
const excel = JSON.parse(
  readFileSync(path.join(root, 'engine/crates/canvas-calc/tests/excel.json'), 'utf8'),
);
const checked = Object.entries(excel).map(([name, { data, formulas: list, ...rows }]) => ({
  name,
  ...rows,
  cells: [...data, ...list.map(([row, formula]) => [row, 2, { formula }])],
}));
/** @type {object[]} */
const requests = [
  // Every function once or more, over the same small set of data.
  {
    op: 'load',
    workbook: {
      sheets: [
        { name: 'Formulas', cells: formulas.list.map((f, i) => alone(f, i * 20 + 1)) },
        { name: 'Data', cells: formulas.data },
      ],
    },
  },
  { op: 'read', range: { sheet: 0, top: 1, left: 1, bottom: 1048576, right: 16384 } },
  {
    op: 'load',
    workbook: { sheets: [{ name: 'Large', cells: large.map((f, i) => alone(f, i + 1)) }] },
  },
  { op: 'load', workbook: { sheets: checked } },
  // Then a workbook with names and a table, edited step by step.
  ...steps,
];

const run = spawnSync(native, {
  input: requests.map((r) => JSON.stringify(r)).join('\n'),
  encoding: 'utf8',
  maxBuffer: 1 << 28,
});
if (run.status !== 0) throw new Error(`The native build failed: ${run.stderr || run.error}`);
const expected = run.stdout.trimEnd().split('\n');
if (expected.length !== requests.length) throw new Error('The native build skipped a request.');

const calc = await createCalc(await WebAssembly.compile(readFileSync(wasm)));
let compared = 0;
let failed = 0;
/** @param {unknown} a @param {unknown} b @param {string} where */
const compare = (a, b, where) => {
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
    for (const key of keys) compare(a[key], b[key], `${where}.${key}`);
    return;
  }
  compared++;
  if (Object.is(a, b)) return;
  failed++;
  console.error(`${where}: native ${JSON.stringify(a)}, WebAssembly ${JSON.stringify(b)}`);
};
requests.forEach((request, i) => {
  const { op, ...rest } = request;
  const wanted = JSON.parse(expected[i]);
  let got;
  try {
    got = { ok: calc[op](...Object.values(rest)) };
  } catch (error) {
    if (!(error instanceof CalcError) || error.fatal) throw error;
    got = { error: error.message };
  }
  compare(wanted, got, `request ${i + 1} (${op})`);
});

// The clock and the time zone come from the page: both builds must land on the same day and hour.
const clock = {
  timezone: 'Asia/Kolkata',
  sheets: [{ name: 'S', cells: [alone('=NOW()', 1), alone('=RAND()', 2), alone('=RAND()', 3)] }],
};
const [now, one, two] = calc.load(clock).changed.map((c) => c.after);
const india = Date.now() / 86400000 + 25569 + 5.5 / 24;
if (Math.abs(now - india) > 1 / 1440) {
  failed++;
  console.error(`NOW() in India gave ${now}; the clock says ${india}.`);
}
if (one === two || !(one >= 0 && one < 1)) {
  failed++;
  console.error(`RAND() gave ${one} and ${two}.`);
}

// JSON cannot carry these, and a blank would add up to a number.
const nan = {
  sheets: [{ name: 'S', cells: [[1, 1, NaN], [2, 1, Infinity], alone('=SUM(A1:A2)', 3)] }],
};
const [sum] = calc.load(nan).changed;
if (sum.after?.error !== '#NUM!') {
  failed++;
  console.error(`The sum of NaN and infinity gave ${JSON.stringify(sum.after)}.`);
}

if (failed) {
  console.error(`${failed} of ${compared} values differ between the native build and WebAssembly.`);
  process.exit(1);
}
console.warn(`${compared} values agree to the last bit between the native build and WebAssembly.`);
