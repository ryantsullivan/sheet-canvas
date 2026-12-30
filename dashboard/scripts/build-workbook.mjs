// Builds what the demo opens: the workbook's own code as WebAssembly, and the examples' documents.
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '../..');
const out = join(root, 'dashboard/demo/public');
const cargo = (...args) => execFileSync('cargo', args, { cwd: root, stdio: 'inherit' });

mkdirSync(out, { recursive: true });
cargo('build', '--locked', '--release', '-p', 'sheet-wasm', '--target', 'wasm32-wasip1');
copyFileSync(join(root, 'target/wasm32-wasip1/release/sheet_wasm.wasm'), join(out, 'sheet.wasm'));
for (const [folder, name] of [
  ['harbour-kayaks', 'kayaks'],
  ['lake-hire', 'lake'],
]) {
  const example = ['--example', 'document', '--', `examples/${folder}.sheet`];
  cargo('run', '--locked', '-p', 'sheet-live', ...example, join(out, `${name}.bin`));
}
