// Puts DuckDB and its Excel reader into .duckdb: node plugin/duckdb.mjs [folder] [system, such as win32-x64]
// DuckDB comes from the Python package index and its reader from extensions.duckdb.org, in the one version that
// plugin/duckdb.json names. Both are checked against the sums there, and DuckDB itself checks the signature of the
// reader when it loads it.
import { createHash } from 'node:crypto';
import { chmod, mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gunzipSync, inflateRawSync } from 'node:zlib';

const here = new URL('.', import.meta.url);
const folder = process.argv[2] ?? fileURLToPath(new URL('../.duckdb', here));
const system = process.argv[3] ?? `${process.platform}-${process.arch}`;
const { version, files } = JSON.parse(await readFile(new URL('duckdb.json', here), 'utf8'));
if (!files[system]) throw new Error(`There is no DuckDB for ${system} in plugin/duckdb.json.`);

/** The bytes of the first file in a zip whose name ends in `end`. */
function unzip(zip, end) {
  let at = zip.lastIndexOf(Buffer.from('PK\x05\x06', 'latin1'));
  const count = zip.readUInt16LE(at + 10);
  at = zip.readUInt32LE(at + 16);
  for (let i = 0; i < count; i++) {
    const [method, packed] = [zip.readUInt16LE(at + 10), zip.readUInt32LE(at + 20)];
    const [name, extra, note] = [28, 30, 32].map((o) => zip.readUInt16LE(at + o));
    if (zip.toString('utf8', at + 46, at + 46 + name).endsWith(end)) {
      const local = zip.readUInt32LE(at + 42);
      const start = local + 30 + zip.readUInt16LE(local + 26) + zip.readUInt16LE(local + 28);
      const bytes = zip.subarray(start, start + packed);
      return method === 0 ? bytes : inflateRawSync(bytes);
    }
    at += 46 + name + extra + note;
  }
  throw new Error(`There is no ${end} in the package.`);
}

async function fetched({ url, sha256 }) {
  const answer = await fetch(url);
  if (!answer.ok) throw new Error(`${url} answered ${answer.status}.`);
  const bytes = Buffer.from(await answer.arrayBuffer());
  const sum = createHash('sha256').update(bytes).digest('hex');
  if (sum !== sha256) throw new Error(`${url} is not the file it should be.`);
  return bytes;
}

const program = system.startsWith('win32') ? 'duckdb.exe' : 'duckdb';
await mkdir(folder, { recursive: true });
await writeFile(join(folder, program), unzip(await fetched(files[system].shell), `/${program}`));
await chmod(join(folder, program), 0o755);
const reader = 'excel.duckdb_extension';
await writeFile(join(folder, reader), gunzipSync(await fetched(files[system].excel)));
console.log(`DuckDB ${version} for ${system} is in ${folder}.`);
