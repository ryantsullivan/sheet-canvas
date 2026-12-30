#!/usr/bin/env node
// @ts-check
/**
 * Builds the site of the whole suite: what the canvases are, one after the other, and how to install them.
 *
 *   node plugin/suite.mjs <canvas-suite repository> <folder with the canvases' repositories> --out <folder>
 *
 * Each canvas is shown with the words and the picture of its own site, so nothing is written twice. A canvas that
 * is not in the folder, or has no `site/site.json` yet, is left out. One that the marketplace does not list is
 * shown as not released. The install steps, the limits and the help come from the README of canvas-suite, and
 * `site/site.json` there has the promise at the top and what the canvases share.
 */
import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import {
  FAMILY,
  SITES,
  common,
  design,
  emblem,
  licence,
  must,
  pictured,
  sections,
  shot,
  write,
} from './site.mjs';
import { escape, inline, markdown } from './site-markdown.mjs';

/**
 * @typedef {object} Suite
 * @property {string} title the promise at the top
 * @property {string} text what the suite is, with {things} for what the canvases make
 * @property {string} search what the site is, for a search engine
 * @property {{ name: string, title: string, text: string }[]} [soon] canvases to come, until they have a site
 * @property {{ title: string, text: string }[]} together what the canvases share
 */

/** What each canvas makes, within a sentence. @type {Record<string, string>} */
const THINGS = {
  doc: 'documents',
  deck: 'slides',
  sheet: 'spreadsheets',
  design: 'designs',
  motion: 'clips',
};

/** @param {string[]} words */
const list = (words) =>
  words.length < 2 ? words.join('') : `${words.slice(0, -1).join(', ')} and ${words.at(-1)}`;

/** @param {string} repo canvas-suite @param {string} folder where the canvases' repositories are */
export function suite(repo, folder) {
  /** @type {Suite} */
  const site = JSON.parse(readFileSync(join(repo, 'site/site.json'), 'utf8'));
  /** @type {{ plugins: { name: string }[] }} */
  const market = JSON.parse(readFileSync(join(repo, '.claude-plugin/marketplace.json'), 'utf8'));
  const all = sections(readFileSync(join(repo, 'README.md'), 'utf8'));
  const { files, copies } = common('canvas-suite');

  const here = FAMILY.map(([id]) => ({ id, name: `${id}-canvas` }))
    .map((one) => ({ ...one, repo: join(folder, one.name) }))
    .filter((one) => existsSync(join(one.repo, 'site/site.json')));
  if (!here.length) throw new Error(`No canvas with a site/site.json is in ${folder}`);

  const canvases = here.map(({ id, name, repo: from }, at) => {
    const own = JSON.parse(readFileSync(join(from, 'site/site.json'), 'utf8'));
    const readme = sections(readFileSync(join(from, 'README.md'), 'utf8'));
    const intro = must(readme.find((s) => s.title === name)?.body, `introduction of ${name}`);
    const says = must(/^[^]*?\.(?=\s)/.exec(intro.trim())?.[0], `first sentence of ${name}`);
    const { ground, ink } = emblem(name);
    copies[`icons/${name}.svg`] = join(design, `plugin-icons/${name}.svg`);
    copies[`pictures/${name}.png`] = join(from, `assets/readme/${own.hero}.png`);
    const picture = shot(
      from,
      own.hero,
      `pictures/${name}.png`,
      pictured(readme),
      own.pictures[own.hero],
      {
        whole: true,
        now: !at,
      },
    );
    const released = market.plugins.some((plugin) => plugin.name === name);
    return {
      tile: `<a href="#${id}"><img src="icons/${name}.svg" alt="${escape(name)}" width="512" height="512"></a>`,
      band: `<section class="canvas" id="${id}" style="--ground:${ground};--on-ground:${ink}"><div class="in"><div>
<h2>${escape(own.title)}</h2><p>${inline(says.replace(/\s+/g, ' '))}</p>
<div class="go"><a href="${SITES}/${name}/">Read about ${name}</a>${released ? '' : '<span>Not released yet</span>'}</div>
</div>${picture}</div></section>`,
    };
  });

  const soon = (site.soon ?? []).filter(({ name }) => !here.some((one) => one.name === name));
  for (const { name } of soon)
    copies[`icons/${name}.svg`] = join(design, `plugin-icons/${name}.svg`);

  const start = all.findIndex((s) => s.title === 'Install');
  const install = must(all[start], 'section Install in README.md');
  const rest = all.slice(start + 1);
  const under = rest.slice(
    0,
    rest.findIndex((s) => s.level < 3),
  );
  /** @param {string} title */
  const body = (title) =>
    must(
      all.find((s) => s.title === title),
      `section ${title} in README.md`,
    ).body;
  // A link to another part of the README has no place to go here, so it keeps the words.
  /** @param {string} text */
  const words = (text) => markdown(text.replace(/\[([^\]]+)\]\(#[^)]+\)/g, '"$1"'));

  files['index.html'] = `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>canvas-suite</title>
<meta name="description" content="${escape(site.search)}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="icon" href="icon.svg">
<link rel="stylesheet" href="tokens.css">
<link rel="stylesheet" href="site.css">
<style>:root{--ground:#221a2c;--on-ground:#fffaf0}</style>
</head>
<body class="suite">
<header><div class="in"><a class="name" href="#top"><img src="icon.svg" alt="" width="32" height="32">canvas-suite</a>
<nav aria-label="On this page"><a href="#${here[0]?.id}">Canvases</a><a href="#install">Install</a><a href="#help">Help</a><a href="https://github.com/ryantsullivan/canvas-suite">GitHub</a></nav></div></header>
<main>
<section class="hero" id="top"><div class="in">
<h1>${escape(site.title)}</h1><p>${inline(site.text.replace('{things}', list(here.map(({ id }) => THINGS[id] ?? id))))}</p>
<div class="go"><a class="button" href="#install">Install</a></div>
<div class="tiles">${canvases.map((c) => c.tile).join('')}</div></div></section>
${canvases.map((c) => c.band).join('\n')}
${
  soon.length
    ? `<section class="soon" id="soon"><div class="in"><h2>Coming soon</h2><div>${soon
        .map(
          (one) =>
            `<div><img src="icons/${one.name}.svg" alt="" width="96" height="96"><div><h3>${escape(one.title)}</h3><p>${inline(one.text)}</p></div></div>`,
        )
        .join('')}</div></div></section>`
    : ''
}
<div class="in">
<section class="together"><h2>What they share</h2><div>${site.together
    .map((one) => `<div><h3>${escape(one.title)}</h3><p>${inline(one.text)}</p></div>`)
    .join('')}</div></section>
<section class="read" id="install"><h2>Install</h2>${words(install.body)}
${under.map((s) => `<details><summary>${escape(s.title)}</summary>${words(s.body)}</details>`).join('\n')}</section>
<section class="read" id="help"><h2>Good to know</h2>${words(body('Good to know'))}
<h2>When something is wrong</h2>${words(body('When something is wrong'))}</section>
</div>
</main>
<footer><div class="in"><p>The companies and figures in the pictures are made up.${licence(repo)}</p></div></footer>
<dialog aria-label="The whole picture"><button type="button">Close</button><div tabindex="0"><img alt=""></div></dialog>
<script src="site.js"></script>
</body>
</html>
`;
  return { files, copies };
}

/** @param {string[]} args */
function main(args) {
  const out = args[args.indexOf('--out') + 1];
  if (!args[0] || !args[1] || !args.includes('--out') || !out)
    throw new Error(
      'Usage: node plugin/suite.mjs <canvas-suite repository> <folder of the canvases> --out <folder>',
    );
  const count = write(out, suite(resolve(args[0]), resolve(args[1])));
  console.log(`canvas-suite: ${count} files in ${out}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href)
  main(process.argv.slice(2));
