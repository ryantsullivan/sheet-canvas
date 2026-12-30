// Writes THIRD-PARTY-NOTICES.txt: the licence of everything by other people that this repository holds itself.
// That is what is inside the built scripts and the page that are committed, the fonts, and the changed copies of
// crates in engine/patches. Packages that are only named in a lock file are not here; each canvas names those that
// it ships (plugin/notices.mjs), and takes what the engine's crates carry from this file. `--check` fails when the
// committed file is not what the sources give.
import { readFile, readdir, writeFile } from 'node:fs/promises';
import { basename, dirname, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { CARRIED, RULE, text, tidy } from '../plugin/notices.mjs';
import { homeBuild } from './home-page.mjs';
import { RUNTIMES, runtimeBuild } from './look-runtime.mjs';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const OUT = join(root, 'THIRD-PARTY-NOTICES.txt');
const FONTS = 'engine/crates/canvas-look/fonts';

/** The fonts in FONTS that share each licence file there. */
const FAMILIES = {
  'LICENSE-inter.txt': ['Inter (font)', 'inter-'],
  'LICENSE-jetbrains-mono.txt': ['JetBrains Mono (font)', 'jetbrains-mono-'],
  'LICENSE-noto-sans-symbols-2.txt': ['Noto Sans Symbols 2 (font)', 'noto-sans-symbols-2-'],
  'LICENSE-twemoji.txt': ['Twemoji, made into a font', 'twemoji-'],
};

/** The npm packages of which a build took in at least one byte, by the folder of each. */
async function packagesIn({ metafile }) {
  const found = new Map();
  for (const { inputs } of Object.values(metafile.outputs)) {
    for (const [path, { bytesInOutput }] of Object.entries(inputs)) {
      if (!path.includes('node_modules/') || bytesInOutput === 0) continue;
      // The last node_modules in the path has the package, whose name can have a scope before it.
      const [, before, name] = /^(.*node_modules\/)((?:@[^/]+\/)?[^/]+)/.exec(path);
      found.set(join(root, before + name), undefined);
    }
  }
  const read = async (dir) => {
    const { name, version, license, author } = JSON.parse(
      await readFile(join(dir, 'package.json'), 'utf8'),
    );
    const authors = [author?.name ?? author].filter(Boolean);
    return { name, version, licence: license ?? 'see below', authors, dir };
  };
  return Promise.all([...found.keys()].map(read));
}

export async function notices() {
  /** Each licence text, with every part that has it and the crates that carry the part. */
  const byText = new Map();
  const add = (body, part, crate) => {
    if (!byText.has(body)) byText.set(body, new Map());
    const parts = byText.get(body);
    parts.set(part, (parts.get(part) ?? new Set()).add(crate));
  };
  const builds = await Promise.all([
    homeBuild().then((built) => ['canvas-engine', built]),
    ...Object.keys(RUNTIMES).map(async (file) => [file.split('/')[0], await runtimeBuild(file)]),
  ]);
  for (const [crate, built] of builds) {
    for (const p of await packagesIn(built)) {
      add(text(p), `${p.name} ${p.version} (${p.licence})`, crate);
    }
  }

  const fonts = await readdir(join(root, FONTS));
  const known = Object.entries(FAMILIES);
  for (const file of fonts.filter((name) => !name.startsWith('LICENSE'))) {
    const family = known.find(([, [, start]]) => file.startsWith(start));
    if (!family) throw new Error(`${FONTS}/${file} has no licence here. Add it to FAMILIES.`);
    add(tidy(await readFile(join(root, FONTS, family[0]), 'utf8')), family[1][0], 'canvas-look');
  }

  // A stand-in of ours for someone else's crate has no licence file, since nothing in it is theirs.
  const patches = join(root, 'engine/patches');
  for (const name of await readdir(patches)) {
    const licence = (await readdir(join(patches, name))).find((file) => /^licen[cs]e/i.test(file));
    if (!licence) continue;
    const manifest = await readFile(join(patches, name, 'Cargo.toml'), 'utf8');
    const value = (key) => new RegExp(`^${key} = "(.*)"`, 'm').exec(manifest)?.[1];
    const part = `${name} ${value('version')} (${value('license')}), with changes of ours`;
    add(tidy(await readFile(join(patches, name, licence), 'utf8')), part, `engine/patches/${name}`);
  }

  const entries = [...byText]
    .map(([body, parts]) => {
      const lines = [...parts].map(
        ([part, crates]) => `${part}${CARRIED}${[...crates].sort().join(' and ')}`,
      );
      return `${lines.sort().join('\n')}\n\n${body}`;
    })
    .sort((a, b) => (a < b ? -1 : 1));
  const intro = `Third-party notices

canvas-design holds the work of other people below, each part under its own licence: what is inside the built
scripts and the page of all files, the fonts, and changed copies of libraries. Each line says which of the engine's
crates, or which folder, has the part. This file is written by scripts/notices.mjs.

The licences of what the toolchains link into an engine are in plugin/notices.`;
  return [intro, ...entries].join(`\n\n${RULE}\n\n`) + '\n';
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const now = await notices();
  const name = relative(root, OUT).split(sep).join('/');
  if (!process.argv.includes('--check')) {
    await writeFile(OUT, now);
    console.warn(`Wrote ${basename(OUT)}, ${Math.round(now.length / 1024)} KB.`);
  } else if ((await readFile(OUT, 'utf8').catch(() => '')) !== now) {
    console.error(`${name} is out of date. Run pnpm notices and commit it.`);
    process.exitCode = 1;
  }
}
