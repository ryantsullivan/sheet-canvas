#!/usr/bin/env node
// Checks every workbook under examples/ and the neutral kit's sheet add-on against the schemas, so
// the files, the schemas, docs/FORMAT.md and docs/KITS.md cannot drift apart. The .cells files are checked by the Rust tests.
//
//   node scripts/check-schemas.mjs [workbook folder...]
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import Ajv from 'ajv/dist/2020.js';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const read = (file) => JSON.parse(readFileSync(file, 'utf8'));

const ajv = new Ajv({ allErrors: true, allowUnionTypes: true, strictRequired: false });
for (const file of readdirSync(path.join(root, 'schemas'))) {
  ajv.addSchema(read(path.join(root, 'schemas', file)));
}

/** The schema of each folder's files. */
const FOLDERS = {
  sheets: 'sheet',
  tables: 'table',
  charts: 'chart',
  dashboards: 'dashboard',
  data: 'data',
  pivots: 'pivot',
  scenarios: 'scenario',
  walkthroughs: 'walkthrough',
  comments: 'comment',
  suggestions: 'suggestion',
  publish: 'sheet-range.v1',
};

/** Every JSON file of a workbook, with the schema it follows. */
function* files(book) {
  yield ['workbook.json', 'workbook'];
  if (existsSync(path.join(book, 'styles.json'))) yield ['styles.json', 'styles'];
  for (const [folder, schema] of Object.entries(FOLDERS)) {
    if (!existsSync(path.join(book, folder))) continue;
    for (const file of readdirSync(path.join(book, folder)).sort()) {
      if (file.endsWith('.json')) yield [path.join(folder, file), schema];
    }
  }
}

const examples = path.join(root, 'examples');
const given = process.argv.slice(2);
const books = given.length
  ? given
  : readdirSync(examples)
      .filter((name) => name.endsWith('.sheet'))
      .map((name) => path.join(examples, name));

let checked = 0;
let failures = 0;
/** @param {string} file @param {string} schema */
function check(file, schema) {
  const validate = ajv.getSchema(`${schema}.schema.json`);
  checked++;
  if (validate(read(file))) return;
  for (const error of validate.errors) {
    failures++;
    console.error(`${file}${error.instancePath}: ${error.message}`);
  }
}
for (const book of books) {
  for (const [file, schema] of files(book)) check(path.join(book, file), schema);
}
if (!given.length) {
  check(path.join(root, 'kits/neutral/canvases/sheet/sheet.json'), 'kit-sheet');
}
if (failures || !checked) {
  console.error(checked ? `${failures} problems.` : 'No workbooks to check.');
  process.exit(1);
}
console.log(`${checked} files follow their schemas.`);
