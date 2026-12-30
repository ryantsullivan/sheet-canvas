// What src/scene.rs loads before a scene: a small DOM, React, and the player that a page runs too, so
// a render shows what the preview showed. Built into runtime.js by `pnpm look:runtime`.
import '../../canvas-look/js/polyfills.js';
import '../../canvas-look/js/intl.js';
import './page.js';
import { parseHTML } from 'linkedom';
import * as React from 'react';
import * as jsx from 'react/jsx-runtime';
import { playScene } from '../../../../src/motion/player.ts';
import * as motion from '../../../../src/motion/scene.ts';
import { installClock } from './clock.js';
import { source } from './modules.js';
import { document as drawingOf, outline, outlines } from './xml.js';

const G = globalThis;
const modules = { react: React, 'react/jsx-runtime': jsx, '@motion': motion };
const { document } = parseHTML('<html><body></body></html>');
G.document = document;
const setClock = installClock();

/** Asks the host, which finds the elements in the drawing by the numbers they get there. */
const measure = (drawing, elements) => JSON.parse(G.__measure(drawing, elements.length));
const frame = () => document.querySelector('svg');
/** Most shapes stay as they are when the scene draws again. */
const known = new Map();
const ruler = {
  plain: true,
  boxes(elements) {
    const numbers = new Map(elements.map((element, i) => [element, i]));
    const answers = measure(drawingOf(frame(), numbers), elements);
    return answers.map((answer) => answer.box);
  },
  lengths(shapes) {
    const forms = shapes.map(outline);
    if (known.size > 10_000) known.clear();
    const fresh = [...new Set(forms)].filter((form) => !known.has(form));
    if (fresh.length) {
      const answers = measure(outlines(frame(), fresh), fresh);
      fresh.forEach((form, i) => known.set(form, answers[i].length));
    }
    return forms.map((form) => known.get(form) ?? 0);
  },
};

/** Where src/paint.rs finds the picture of a film. */
const films = { still: (_, src, time) => `film:${src}@${time.toFixed(6)}` };

let player;
let thrown = null;
const failed = (error) => (thrown ??= String(error?.message ?? error));
const answer = () => {
  // A text and not an error, so that the host has the scene's own words.
  if (thrown !== null) throw thrown;
  return drawingOf(player.svg);
};
G.__motion = {
  modules,
  source: (name) => source(modules, name),
  start(Scene, input) {
    if (typeof Scene !== 'function') throw 'The scene has no default export to draw.';
    player = playScene(document.body, { ...input, Scene, ruler, films, onError: failed });
  },
  /** The tracks for which there is no element on this frame. */
  missing: () => player.missing(),
  /** What the scene drew that only a browser can show, by name. */
  browserOnly() {
    const all = player.svg.querySelectorAll(
      'foreignObject *, animate, animateMotion, animateTransform, set',
    );
    return [...new Set([...all].map((it) => it.localName))];
  },
  /** The frame at a time, as an SVG document. */
  frame(time) {
    setClock(time);
    player.seek(time);
    return answer();
  },
};
