#!/usr/bin/env node
// Builds the page's live workbook to WebAssembly (crates/sheet-wasm) and puts it where the page
// imports it as a hashed asset: canvas/src/generated/sheet.wasm.
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '..');
const target = resolve(repo, process.env.CARGO_TARGET_DIR ?? 'target');
execFileSync(
  'cargo',
  ['build', '--locked', '-p', 'sheet-wasm', '--target', 'wasm32-wasip1', '--release'],
  { cwd: repo, stdio: 'inherit' },
);
const to = join(repo, 'canvas/src/generated/sheet.wasm');
mkdirSync(dirname(to), { recursive: true });
copyFileSync(join(target, 'wasm32-wasip1/release/sheet_wasm.wasm'), to);
console.log(`canvas/src/generated/sheet.wasm: ${Math.round(statSync(to).size / 1024)} KB`);
