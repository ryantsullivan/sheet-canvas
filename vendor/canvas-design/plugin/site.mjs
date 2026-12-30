#!/usr/bin/env node
// @ts-check
/**
 * Builds the documentation site of a canvas plugin. Every plugin has the same pages in the same look, and the
 * README stays the one place where a feature is described:
 *
 *   node plugin/site.mjs <plugin's repository> --out <folder> [--one-page]
 *
 * From the README come the install commands, the first steps, the details of each feature, the commands, the
 * keys, the files, the limits and what to do when something is wrong. `site/site.json` in the plugin's
 * repository adds what a site needs and a README has no place for: a short line for each feature, something to
 * ask for, and which part of a picture to show. The build stops when a feature of the README is missing there,
 * so the two cannot drift apart.
 *
 * It writes one file for each page, for a web host. With `--one-page` all pages are in one file that turns them
 * itself, which is how a draft is shown before anything is public.
 */
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { code, escape, inline, markdown } from './site-markdown.mjs';

const here = import.meta.dirname;
export const design = resolve(here, '..');

/**
 * @typedef {[number, number, number, number]} Crop left, top, width and height, in percent of the picture
 * @typedef {{ crop?: Crop, phone?: Crop }} Shown
 * @typedef {{ text: string, ask?: string, picture?: string }} Feature
 * @typedef {object} Site
 * @property {string} title the promise at the top of the first page
 * @property {string} thing what the plugin calls its file, such as "workbook"
 * @property {string} repo the owner and name on GitHub
 * @property {string} search what the site is, for a search engine
 * @property {string} hero the picture on the first page
 * @property {{ title: string, text: string, picture: string, feature: string }[]} highlights
 * @property {{ title: string, features: Record<string, Feature> }[]} guide
 * @property {Record<string, Shown>} pictures how each picture is cropped, by its name
 * @property {string[]} [skip] problems of the README that do not belong on a public site
 */

/** @type {[string, string][]} */
const PAGES = [
  ['index', 'Overview'],
  ['start', 'Get started'],
  ['guide', 'Guide'],
  ['reference', 'Reference'],
  ['help', 'Help'],
];

/** The star beside "Ask AI", the same as in the canvases: Sparkles of Lucide (ISC licence). */
const SPARKLE =
  '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594z"/><path d="M20 2v4"/><path d="M22 4h-4"/><circle cx="4" cy="20" r="2"/></svg>';

/** Where the sites are. Each canvas has a folder of its own name there. */
export const SITES = 'https://ryantsullivan.github.io';

/** The canvases, in the order of the family. @type {[string, string][]} */
export const FAMILY = [
  ['doc', 'Documents'],
  ['deck', 'Slides'],
  ['sheet', 'Spreadsheets and dashboards'],
  ['design', 'Screens and prototypes'],
  ['motion', 'Animated clips'],
];

/** @template T @param {T | undefined | null} value @param {string} what @returns {T} */
export const must = (value, what) => {
  if (value === undefined || value === null) throw new Error(`There is no ${what}`);
  return value;
};

/** @param {string} text */
const slug = (text) =>
  text
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '');

/**
 * The README as sections, by their headings. What stands between source-only marks is left out, as in the plugin.
 * @param {string} readme
 */
export function sections(readme) {
  const text = readme.replace(/<!-- source-only -->[^]*?<!-- \/source-only -->\n?/g, '');
  /** @type {{ level: number, title: string, body: string }[]} */
  const found = [];
  let fenced = false;
  for (const line of text.split('\n')) {
    if (/^\s*```/.test(line)) fenced = !fenced;
    const heading = fenced ? null : /^(#{1,3}) (.+)$/.exec(line);
    const last = found.at(-1);
    if (heading)
      found.push({ level: (heading[1] ?? '').length, title: heading[2] ?? '', body: '' });
    else if (last)
      last.body += `${line}
`;
  }
  return found;
}

/** @param {string} hex */
const channels = (hex) => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));

/** @param {number[]} rgb */
const light = (rgb) => {
  const [r = 0, g = 0, b = 0] = rgb.map((v) => {
    const c = v / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};

/**
 * The colors of the band at the top, from the ground of the plugin's icon. Its words are cream, on a ground made
 * dark enough to read them, or dark where the ground is a light one.
 * @param {string} ground
 */
export function band(ground) {
  const rgb = channels(ground);
  const cream = light(channels('#fffaf0'));
  if ((light(rgb) + 0.05) / (light(channels('#160c20')) + 0.05) > 7)
    return { ground, ink: '#160c20' };
  let shade = rgb;
  while ((cream + 0.05) / (light(shade) + 0.05) < 5.2) shade = shade.map((v) => v * 0.98);
  return {
    ground: `#${shade.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('')}`,
    ink: '#fffaf0',
  };
}

/** What each picture shows, from the README. @param {ReturnType<typeof sections>} all */
export const pictured = (all) => {
  /** @type {Record<string, string>} */
  const alts = {};
  for (const s of all)
    for (const [, alt = '', file = ''] of s.body.matchAll(
      /!\[([^\]]*)\]\(assets\/readme\/([\w-]+)\.png\)/g,
    ))
      alts[file] = alt;
  return alts;
};

/**
 * A picture of a README, cut to the part that matters.
 * @param {string} repo @param {string} file @param {string} to where the site has it
 * @param {Record<string, string>} alts @param {Shown} [shown] @param {{ whole?: boolean, now?: boolean }} [how]
 */
export const shot = (repo, file, to, alts, shown = {}, { whole = false, now = false } = {}) => {
  const alt = must(alts[file], `picture ${file} in README.md`);
  const { crop = [0, 0, 100, 100], phone = crop } = shown;
  const wide = whole ? [0, 0, 100, 100] : crop;
  const png = readFileSync(join(repo, `assets/readme/${file}.png`));
  const [w, h] = [png.readUInt32BE(16), png.readUInt32BE(20)];
  const at = [
    `--wide:${w}`,
    `--high:${h}`,
    ...wide.map((v, n) => `--${'xywh'[n]}:${v}`),
    ...phone.map((v, n) => `--p${'xywh'[n]}:${v}`),
  ];
  return `<a class="shot" href="${to}" style="${at.join(';')}"><img src="${to}" alt="${escape(alt)}" width="${w}" height="${h}"${now ? '' : ' loading="lazy"'}></a>`;
};

/** The colors and the shapes of a plugin's icon. @param {string} name */
export const emblem = (name) => {
  const icon = readFileSync(join(design, `plugin-icons/${name}.svg`), 'utf8');
  const colors = band(must(/<rect[^>]*fill="(#\w{6})"/.exec(icon)?.[1], 'ground in the icon'));
  // The shapes of the icon without their ground, for the band.
  const art = icon
    .replace(/<rect[^>]*\/>/, '')
    .replace(/role="img" aria-label="[^"]*"/, 'aria-hidden="true" class="art"')
    .replaceAll(`${name}-`, 'art-');
  return { ...colors, art };
};

/** What every site has: its fonts, colors, look and script. @param {string} name */
export const common = (name) => {
  const fonts = join(design, 'engine/crates/canvas-look/fonts');
  /** @type {Record<string, string>} */
  const copies = {
    'fonts/inter.woff2': join(fonts, 'inter-latin-wght-normal.woff2'),
    'fonts/mono.woff2': join(fonts, 'jetbrains-mono-latin-wght-normal.woff2'),
    'icon.svg': join(design, `plugin-icons/${name}.svg`),
    'tokens.css': join(design, 'src/styles/tokens.css'),
  };
  for (const font of ['inter', 'jetbrains-mono'])
    copies[`fonts/LICENSE-${font}.txt`] = join(fonts, `LICENSE-${font}.txt`);
  /** @type {Record<string, string>} */
  const files = {
    'site.css': readFileSync(join(here, 'site/site.css'), 'utf8'),
    'site.js': readFileSync(join(here, 'site/site.js'), 'utf8'),
  };
  return { files, copies };
};

/** @param {string} repo */
export const licence = (repo) => {
  const terms = join(repo, 'LICENSE');
  return existsSync(terms) && readFileSync(terms, 'utf8').startsWith('MIT License')
    ? ' Free to use, change and share under the MIT license.'
    : '';
};

/** Writes a site into a folder. @param {string} out @param {ReturnType<typeof common>} site */
export function write(out, { files, copies }) {
  for (const folder of ['pictures', 'icons', 'fonts']) {
    rmSync(join(out, folder), { recursive: true, force: true });
    mkdirSync(join(out, folder), { recursive: true });
  }
  for (const [file, text] of Object.entries(files)) writeFileSync(join(out, file), text);
  for (const [file, source] of Object.entries(copies)) copyFileSync(source, join(out, file));
  return Object.keys(files).length + Object.keys(copies).length;
}

/**
 * @param {string} repo the plugin's repository
 * @param {{ onePage?: boolean }} [options]
 * @returns {{ files: Record<string, string>, copies: Record<string, string> }}
 */
export function build(repo, { onePage = false } = {}) {
  /** @type {Site} */
  const site = JSON.parse(readFileSync(join(repo, 'site/site.json'), 'utf8'));
  const name = must(site.repo.split('/')[1], 'name in "repo" of site/site.json');
  const all = sections(readFileSync(join(repo, 'README.md'), 'utf8'));

  /** @param {string | RegExp} title */
  const section = (title) => {
    const found = all.find((s) =>
      typeof title === 'string' ? s.title === title : title.test(s.title),
    );
    if (!found) throw new Error(`README.md has no section ${title}`);
    return found;
  };

  const from = all.findIndex((s) => s.title === 'What it does') + 1;
  const to = all.findIndex((s, at) => at >= from && s.level < 3);
  const features = all.slice(from, to);
  const placed = site.guide.flatMap((group) => Object.keys(group.features));
  const missing = features.map((s) => s.title).filter((title) => !placed.includes(title));
  const gone = placed.filter((title) => !features.some((s) => s.title === title));
  if (missing.length) throw new Error(`site/site.json says nothing of: ${missing.join('; ')}`);
  if (gone.length) throw new Error(`README.md no longer has: ${gone.join('; ')}`);

  const { files, copies } = common(name);
  const alts = pictured(all);

  /** @param {string} page @param {string} [at] */
  const link = (page, at) => (onePage ? `#${at ?? page}` : `${page}.html${at ? `#${at}` : ''}`);

  /** @param {string} title */
  const featureLink = (title) => link('guide', `guide-${slug(title)}`);

  /** @param {string} file @param {{ whole?: boolean, now?: boolean }} [how] */
  const picture = (file, how) => {
    copies[`pictures/${file}.png`] = join(repo, `assets/readme/${file}.png`);
    return shot(repo, file, `pictures/${file}.png`, alts, site.pictures[file], how);
  };

  /** @param {string} words */
  const ask = (words) => `<div class="ask"><b>${SPARKLE}Ask AI</b><p>${escape(words)}</p></div>`;

  /** @param {string} title */
  const reference = (title) => `<div class="table">${markdown(section(title).body)}</div>`;

  /** The paragraphs that start with a bold sentence, as that sentence and the rest. @param {string} body */
  const bold = (body) =>
    body
      .split(/\n(?=- \*\*)|\n\n(?=\*\*)/)
      .map((entry) => /^\s*(?:- )?\*\*(.+?)\*\*([^]*)$/.exec(entry))
      .filter((entry) => entry !== null)
      .map(([, title = '', rest = '']) => ({
        title: title.replace(/[.,]$/, ''),
        rest: rest.replace(/^[.,]/, '').trim(),
      }));

  const { ground, ink, art } = emblem(name);

  // The first paragraph says what the plugin is, then that it is one for Claude Code, then how it works.
  const intro = section(name).body.trim().split(/\n\n/)[0] ?? '';
  const sentences = intro.replace(/\n/g, ' ').split(/(?<=\.)\s/);
  const install = section('Install').body;
  const paragraphs = install.split(/\n\n/).map((text) => text.trim());
  const how = paragraphs[0]?.startsWith('```') ? '' : (paragraphs[0] ?? '').replace(/:$/, '.');
  const needs = must(
    paragraphs.find((text) => /^(It needs|You need|It runs on)/.test(text)),
    'paragraph under Install that says what the plugin needs',
  );
  const commands = must(/```sh\n([^]*?)```/.exec(install)?.[1], 'install command').trim();
  const first = section(/^Your first /);
  const steps = first.body.slice(0, first.body.search(/\n\n(?=[^\s\d])/));
  // What stands under a heading of its own there, such as templates, goes with the other ways to begin.
  const more = [first.body.slice(steps.length)]
    .concat(
      all
        .slice(all.indexOf(first) + 1, from - 1)
        .filter((s) => s.level === 3)
        .map((s) => `### ${s.title}\n\n${s.body}`),
    )
    .join('\n');
  const where = section(/^Where an? .* is kept$/);
  const wrong = all.find((s) => s.title === 'When something is wrong');
  const problems = bold(wrong?.body ?? '').filter((p) => !site.skip?.includes(p.title));

  /** @type {Record<string, string>} */
  const pages = {
    index: `
<section class="hero"><div class="in">
<h1>${escape(site.title)}</h1>
<p>${inline(sentences[0] ?? '')} A plugin for Claude Code.</p>
<div class="go"><a class="button" href="${link('start')}">Get started</a><a href="${link('guide')}">See what it does</a></div>
<div class="stage">${art}${picture(site.hero, { whole: true, now: true })}</div></div></section>
<div class="in">
<p class="lead">${inline(sentences.slice(2).join(' '))}</p>
${site.highlights
  .map(
    (h) =>
      `<section class="high"><div><h2>${escape(h.title)}</h2><p>${inline(h.text)}</p><a href="${featureLink(h.feature)}">More in the guide</a></div>${picture(h.picture)}</section>`,
  )
  .join('\n')}
<section class="install"><h2>Install it</h2>${how ? markdown(how) : ''}${code(commands)}${markdown(needs)}<p><a href="${link('start')}">All the steps</a></p></section>
<section><h2>Other canvas plugins</h2><p>Each works alone. Together they share one list of your files.</p>
<ul class="family">${FAMILY.filter(([id]) => `${id}-canvas` !== name)
      .map(([id, says]) => {
        copies[`icons/${id}-canvas.svg`] = join(design, `plugin-icons/${id}-canvas.svg`);
        return `<li><img src="icons/${id}-canvas.svg" alt="" width="56" height="56"><div><strong>${id}-canvas</strong><span>${says}</span></div></li>`;
      })
      .join('')}</ul></section>
</div>`,
    start: `<div class="in read"><h1>Get started</h1>
<h2 id="start-install">Install</h2>${markdown(install)}
<h2 id="start-first">${escape(first.title)}</h2><div class="steps">${markdown(steps)}</div>
<details><summary>Other ways to begin</summary>${markdown(more)}</details>
<p class="next"><a href="${link('guide')}">Next: what you can do with it</a></p></div>`,
    guide: `<div class="in guide"><h1>Guide</h1>
<nav aria-label="In this guide">${site.guide
      .map(
        (group) =>
          `<div><strong>${escape(group.title)}</strong>${Object.keys(group.features)
            .map((title) => `<a href="${featureLink(title)}">${escape(title)}</a>`)
            .join('')}</div>`,
      )
      .join('')}</nav><div>
${site.guide
  .map(
    (group) =>
      `<section class="group"><h2>${escape(group.title)}</h2>${Object.entries(group.features)
        .map(
          ([title, f]) =>
            `<article id="guide-${slug(title)}"><h3>${escape(title)}</h3><p>${inline(f.text)}</p>${f.ask ? ask(f.ask) : ''}${f.picture ? picture(f.picture) : ''}<details><summary>Details</summary>${markdown(section(title).body)}</details></article>`,
        )
        .join('\n')}</section>`,
  )
  .join('\n')}</div></div>`,
    reference: `<div class="in read"><h1>Reference</h1>
<h2 id="reference-commands">Commands</h2>${reference('Commands')}
<h2 id="reference-keys">Keys</h2>${reference('Keys')}
<h2 id="reference-files">${escape(where.title)}</h2>${reference(where.title)}</div>`,
    help: `<div class="in read"><h1>Help</h1>
${
  problems.length
    ? `<h2 id="help-wrong">When something is wrong</h2><div class="problems">${problems.map((p) => `<details><summary>${inline(p.title)}</summary>${markdown(p.rest)}</details>`).join('')}</div>`
    : ''
}
<h2 id="help-limits">Good to know</h2>
${markdown(section('Good to know').body).replace('<ul>', '<ul class="limits">')}</div>`,
  };

  /** @param {string} title @param {string} main @param {string} now */
  const page = (title, main, now) => `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>${escape(title)}</title>
<meta name="${onePage ? 'claude:search' : 'description'}" content="${escape(site.search)}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="icon" href="icon.svg">
<link rel="stylesheet" href="tokens.css">
<link rel="stylesheet" href="site.css">
<style>:root{--ground:${ground};--on-ground:${ink}}</style>
</head>
<body>
<header><div class="in"><a class="name" href="${link('index')}"><img src="icon.svg" alt="" width="32" height="32">${name}</a>
<nav aria-label="Pages">${PAGES.slice(1)
    .map(
      ([id, says]) =>
        `<a href="${link(id)}"${id === now ? ' aria-current="page"' : ''}>${says}</a>`,
    )
    .join('')}<a href="https://github.com/${site.repo}">GitHub</a></nav></div></header>
${main}
<footer><div class="in"><p>The companies and figures in the pictures are made up.${licence(repo)}</p></div></footer>
<dialog aria-label="The whole picture"><button type="button">Close</button><div tabindex="0"><img alt=""></div></dialog>
<script src="site.js"></script>
</body>
</html>
`;

  if (onePage) {
    const mains = PAGES.map(
      ([id], at) => `<main id="${id}"${at ? ' hidden' : ''}>${pages[id]}</main>`,
    );
    files['index.html'] = page(name, mains.join('\n'), '');
  } else
    for (const [id, says] of PAGES)
      files[`${id}.html`] = page(
        id === 'index' ? name : `${says}, ${name}`,
        `<main>${pages[id]}</main>`,
        id,
      );
  return { files, copies };
}

/** @param {string[]} args */
function main(args) {
  const out = args[args.indexOf('--out') + 1];
  if (!args[0] || !args.includes('--out') || !out)
    throw new Error('Usage: node plugin/site.mjs <plugin repository> --out <folder> [--one-page]');
  const count = write(out, build(resolve(args[0]), { onePage: args.includes('--one-page') }));
  console.log(`${basename(resolve(args[0]))}: ${count} files in ${out}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href)
  main(process.argv.slice(2));
