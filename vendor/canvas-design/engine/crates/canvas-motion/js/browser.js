// What src/browser.rs loads before a scene in a headless browser: React and the player, and a way to
// wait until everything on the frame shows its moment. Built into browser-runtime.js by
// `pnpm look:runtime`.
import * as React from 'react';
import * as ReactDOM from 'react-dom';
import * as jsx from 'react/jsx-runtime';
import { playScene } from '../../../../src/motion/player.ts';
import * as motion from '../../../../src/motion/scene.ts';
import { installClock } from './clock.js';
import { release, show } from './films.js';
import { drawsWithGraphics, lostGraphics, watchGraphics } from './graphics.js';
import { source } from './modules.js';

const setClock = installClock();
watchGraphics();
let player;
let thrown = null;
const failed = (error) => (thrown ??= String(error?.message ?? error));
addEventListener('error', (event) => {
  // Only says that a size changed twice before it was painted.
  if (!event.error && String(event.message).startsWith('ResizeObserver loop')) return;
  failed(event.error ?? event.message);
});
addEventListener('unhandledrejection', (event) => failed(event.reason));

/** What cannot be shown, in sentences. */
const missing = new Set();
/** The names of the scene's files, by the addresses they have here. */
const names = new Map();
// What does not load says so on the element, which only a listener on the way there hears.
const lost = ({ target }) => {
  // Of a choice of files, the last one that cannot be read leaves nothing.
  if (!(target instanceof Element) || (target.localName === 'source' && target.nextElementSibling))
    return;
  const address = target.currentSrc || target.getAttribute('src') || target.getAttribute('href');
  if (!address) return;
  const film = /^(video|source)$/.test(target.localName);
  missing.add(`The ${film ? 'film' : 'picture'} ${names.get(address) ?? address} cannot be drawn.`);
};
addEventListener('error', lost, true);

/** The pictures that films show at this moment, by element. */
const stills = new Map();
const films = { still: (element) => stills.get(element) };

let families = [];
const checked = new WeakSet();
/** Note the fonts that texts ask for and the scene does not have. */
function checkFonts() {
  const texts = document.createTreeWalker(player.svg, NodeFilter.SHOW_TEXT);
  while (texts.nextNode()) {
    const element = texts.currentNode.parentElement;
    if (checked.has(element) || element.localName === 'style' || !texts.currentNode.data.trim())
      continue;
    checked.add(element);
    const [first] = getComputedStyle(element).fontFamily.split(',');
    const family = first.trim().replace(/^["']|["']$/g, '');
    if (!families.includes(family.toLowerCase())) {
      missing.add(`The scene has no font ${family}, so one of this machine is used.`);
    }
  }
}

const modules = {
  react: React,
  'react-dom': ReactDOM,
  'react/jsx-runtime': jsx,
  '@motion': motion,
};
const address = (parts, type) => URL.createObjectURL(new Blob(parts, { type }));
const file = (base64) => Uint8Array.from(atob(base64), (letter) => letter.charCodeAt(0));

/** The pictures, films and fonts, each in one or more parts. */
const files = new Map();

/** Give each name that a scene can import an address, and the fonts their names. */
async function prepare({ modules: given, images, fonts }) {
  const imports = {};
  const add = (name, text) => (imports[name] = address([text], 'text/javascript'));
  for (const name of Object.keys(modules)) add(name, source(modules, name));
  for (const name of images) {
    const parts = files.get(`image ${name}`) ?? [];
    // A page knows every other kind by its first bytes. The engine goes by those too, not by the name.
    const text = new TextDecoder().decode(parts[0]?.subarray(0, 100)).trimStart().startsWith('<');
    const here = address(parts, text ? 'image/svg+xml' : '');
    names.set(here, name);
    add(name, `export default ${JSON.stringify(here)}`);
  }
  // These have an address beside the scene, so that what they import by `./` is found.
  Object.assign(imports, given);
  const map = document.createElement('script');
  map.type = 'importmap';
  map.textContent = JSON.stringify({ imports });
  document.head.append(map);
  const loaded = fonts.map(async ({ family, weight, italic }, i) => {
    const looks = { weight: weight.join(' '), style: italic ? 'italic' : 'normal' };
    const data = await new Blob(files.get(`font ${i}`) ?? []).arrayBuffer();
    return new FontFace(family, data, looks).load();
  });
  for (const font of await Promise.all(loaded)) document.fonts.add(font);
  families = fonts.map(({ family }) => family.toLowerCase());
  if (fonts.length) document.body.style.fontFamily = JSON.stringify(fonts[0].family);
}

globalThis.__motion = {
  modules,
  /** Take a part of a file. All of them at once would be more than one message can hold. */
  give(name, base64) {
    files.set(name, [...(files.get(name) ?? []), file(base64)]);
    return {};
  },
  /** Take the picture that a film shows at the next moment, or none. */
  still(element, src, base64) {
    URL.revokeObjectURL(stills.get(element));
    if (base64 === null) {
      stills.delete(element);
      if (src !== null) missing.add(`The film ${src} cannot be drawn.`);
    } else stills.set(element, address([file(base64)], ''));
    return {};
  },
  /** Load the scene and draw it. Answers with what it threw. */
  async start(scene, address, input) {
    if (document.readyState === 'loading') {
      await new Promise((done) => document.addEventListener('DOMContentLoaded', done));
    }
    document.documentElement.style.cssText = 'margin: 0; overflow: hidden';
    document.body.style.cssText = `margin: 0; background: ${scene.background ?? 'none'}`;
    let Scene;
    try {
      await prepare(scene);
      ({ default: Scene } = await import(address));
    } catch (error) {
      failed(error);
    }
    if (thrown !== null) return { thrown };
    if (typeof Scene !== 'function') return { thrown: 'The scene has no default export to draw.' };
    player = playScene(document.body, { ...input, Scene, films, onError: failed });
    player.svg.style.display = 'block';
    return { thrown };
  },
  /** Show a moment. Answers once it is on the page, with the tracks that have no element on it. */
  async seek(time) {
    release();
    setClock(time);
    player.seek(time);
    await player.ready();
    await show(player.svg);
    checkFonts();
    const graphics = drawsWithGraphics();
    return { thrown, unused: player.missing(), missing: [...missing], graphics };
  },
  /** Whether what WebGL drew is gone, once the frame has been taken. */
  lost: lostGraphics,
};
