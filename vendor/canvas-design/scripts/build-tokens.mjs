import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { buildTokensCss } from './tokens.mjs';

const out = fileURLToPath(new URL('../src/styles/tokens.css', import.meta.url));
writeFileSync(out, buildTokensCss());
process.stdout.write(`Wrote ${out}\n`);
