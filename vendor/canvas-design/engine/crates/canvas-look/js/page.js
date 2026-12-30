// The page an artboard mounts on inside a plain JavaScript engine: a DOM in JavaScript, with the
// host (src/page.rs) answering every question about layout. Only what React, component libraries and
// charts ask of a browser is here. Built into runtime.js by `pnpm look:runtime`.
import { parseHTML } from 'linkedom';
import { foreign, zones } from './intl.js';

const G = globalThis;
const { width, height, dark, attributes, images } = G.__setup;
const { window, document } = parseHTML(
  '<!doctype html><html><head></head><body><div id="root"></div></body></html>',
);
const html = document.documentElement;
for (const [name, value] of Object.entries(attributes)) html.setAttribute(name, value);

const errors = [];
const gaps = new Set();
const report = (error) => {
  const text = String(error?.message ?? error).slice(0, 500);
  if (!errors.includes(text) && errors.length < 20) errors.push(text);
};

// Time only moves when the host asks for a turn, so a picture never depends on the machine's speed.
let now = 0;
let nextId = 0;
const timers = new Map();
const later = (run, delay = 0, args = [], every = 0) => {
  // A browser waits a moment for 0 as well, and time has to move for a page to settle.
  const at = now + Math.max(1, Number(delay) || 0);
  if (typeof run === 'function') timers.set(++nextId, { id: nextId, at, run, args, every });
  return nextId;
};
const cancel = (id) => void timers.delete(id);
const next = () => {
  let first = null;
  for (const t of timers.values()) if (!first || t.at < first.at) first = t;
  return first;
};

// Layout, asked for again only when the document has changed since the last answer.
const boxes = new Map();
let laidOut = null;
let version = 0;
let answered = -1;
const watched = new Set();
const skipped = new Set(['SCRIPT', 'STYLE', 'TEMPLATE', 'LINK', 'META', 'TITLE']);
const tag = (el) => String(el.tagName).toUpperCase();
// Each element has a number, which the host answers with. See `measure` in src/paint.rs.
const numbers = new WeakMap();
let count = 0;
const number = (el) => numbers.get(el) ?? (numbers.set(el, ++count), count);
function layout() {
  if (answered === version) return;
  answered = version;
  const [markup, css] = [`<!doctype html>${head()}${body()}</html>`, styles()];
  if (markup + css === laidOut) return;
  laidOut = markup + css;
  boxes.clear();
  for (const [id, box] of JSON.parse(G.__layout(markup, css))) boxes.set(id, box);
}
// Where an element is as drawn, then the size of its whole box, of the box inside its border and of its
// content, before any transform.
const NOWHERE = Array(10).fill(0);
function place(el) {
  layout();
  return (
    boxes.get(number(el)) ??
    (el === html ? Array(5).fill([width, height]).flat().fill(0, 0, 2) : NOWHERE)
  );
}
function rect(el) {
  const [x, y, w, h] = place(el);
  return new G.DOMRect(x, y, w, h);
}
class ResizeObserver {
  constructor(run) {
    this.run = run;
    this.sizes = new Map();
  }
  observe(el) {
    this.sizes.set(el, '');
    watched.add(this);
  }
  unobserve(el) {
    this.sizes.delete(el);
  }
  disconnect() {
    this.sizes.clear();
    watched.delete(this);
  }
  tell() {
    const entries = [];
    for (const [target, last] of this.sizes) {
      const [, , , , w, h, , , inner, high] = place(target);
      const contentRect = new G.DOMRect(0, 0, inner, high);
      const size = `${inner}x${high}`;
      if (size === last) continue;
      this.sizes.set(target, size);
      const sizes = [{ inlineSize: inner, blockSize: high }];
      entries.push({
        target,
        contentRect,
        borderBoxSize: [{ inlineSize: w, blockSize: h }],
        contentBoxSize: sizes,
        devicePixelContentBoxSize: sizes,
      });
    }
    if (entries.length) attempt(() => this.run(entries, this));
    return entries.length > 0;
  }
}
// Everything counts as in view, so what a design loads as it scrolls into sight is drawn.
class IntersectionObserver {
  constructor(run) {
    this.run = run;
  }
  observe(target) {
    later(() => {
      const box = rect(target);
      this.run(
        [
          {
            target,
            isIntersecting: true,
            intersectionRatio: 1,
            boundingClientRect: box,
            intersectionRect: box,
            rootBounds: null,
            time: now,
          },
        ],
        this,
      );
    });
  }
  unobserve() {}
  disconnect() {}
  takeRecords() {
    return [];
  }
}
const attempt = (run) => {
  try {
    run();
  } catch (error) {
    report(error);
  }
};

const FEATURES = {
  'prefers-color-scheme': dark ? 'dark' : 'light',
  // Nothing moves in a picture, so a design that can keep still should.
  'prefers-reduced-motion': 'reduce',
  orientation: width > height ? 'landscape' : 'portrait',
  hover: 'hover',
  'any-hover': 'hover',
  pointer: 'fine',
  'any-pointer': 'fine',
  'forced-colors': 'none',
  'display-mode': 'browser',
};
function matchMedia(query) {
  const px = (text) => parseFloat(text) * (/r?em\s*$/.test(text) ? 16 : 1);
  const compare = (a, how, b) =>
    how === '<'
      ? a < b
      : how === '<='
        ? a <= b
        : how === '>'
          ? a > b
          : how === '>='
            ? a >= b
            : a === b;
  const size = { width, height };
  const feature = (text) => {
    const [name, value] = text.split(':').map((part) => part.trim());
    if (value !== undefined) {
      const [, side, of] = /^(min|max)-(width|height)$/.exec(name) ?? [];
      if (side) return compare(size[of], side === 'min' ? '>=' : '<=', px(value));
      return name in size ? size[name] === px(value) : FEATURES[name] === value;
    }
    const parts = text.split(/(<=|>=|<|>|=)/).map((part) => part.trim());
    if (parts.length === 1) return name in size || !['none', undefined].includes(FEATURES[name]);
    const amount = (part) => size[part] ?? px(part);
    for (let i = 1; i < parts.length; i += 2)
      if (!compare(amount(parts[i - 1]), parts[i], amount(parts[i + 1]))) return false;
    return true;
  };
  const condition = (text) => {
    const part = text.trim();
    if (/^not\b/.test(part)) return !condition(part.slice(3));
    if (/\sor\s/.test(part)) return part.split(/\sor\s/).some(condition);
    if (/\sand\s/.test(part)) return part.split(/\sand\s/).every(condition);
    const [, inside] = /^\((.*)\)$/.exec(part) ?? [];
    return inside === undefined ? /^(only\s+)?(screen|all)$/.test(part) || !part : feature(inside);
  };
  return {
    matches: String(query).toLowerCase().split(',').some(condition),
    media: query,
    onchange: null,
    addEventListener() {},
    removeEventListener() {},
    addListener() {},
    removeListener() {},
    dispatchEvent() {
      return true;
    },
  };
}

const styleOf = (el) =>
  new Proxy(
    {},
    {
      get(_, key) {
        if (key === 'getPropertyValue') return (name) => read(el, name);
        if (key === 'length') return 0;
        return typeof key === 'string'
          ? read(
              el,
              key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`),
            )
          : undefined;
      },
    },
  );
const INITIAL = {
  display: 'block',
  position: 'static',
  visibility: 'visible',
  overflow: 'visible',
  'overflow-x': 'visible',
  'overflow-y': 'visible',
  direction: 'ltr',
  transform: 'none',
  'animation-name': 'none',
  'animation-duration': '0s',
  'transition-duration': '0s',
  'pointer-events': 'auto',
  'font-size': '16px',
  opacity: '1',
};
function read(el, name) {
  if (name === 'width' || name === 'height') return `${place(el)[name === 'width' ? 4 : 5]}px`;
  if (name.startsWith('--')) return custom(el, name, 0);
  layout();
  const known = G.__style(number(el), name);
  if (known) return known;
  const own = el.style?.getPropertyValue?.(name);
  if (own && !own.includes('var(')) return own;
  return (
    INITIAL[name] ??
    (/^(margin|padding|border-.*width|inset|top|left|right|bottom)/.test(name) ? '0px' : '')
  );
}
function custom(el, name, depth) {
  layout();
  const value = G.__style(number(el), name);
  return value.replace(/var\(\s*(--[\w-]+)\s*(?:,\s*([^()]*))?\)/g, (_, of, or) =>
    depth > 20 ? '' : custom(el, of, depth + 1) || (or ?? ''),
  );
}

const nothing = () => {};
const pen = new Proxy(
  {},
  {
    get(_, key) {
      if (key === 'measureText') return (text) => ({ width: String(text).length * 7 });
      return () => ({ addColorStop: nothing, data: [], width: 0 });
    },
    set: () => true,
  },
);

Object.assign(G, {
  window: G,
  self: G,
  top: G,
  parent: G,
  document,
  innerWidth: width,
  innerHeight: height,
  devicePixelRatio: 1,
  scrollX: 0,
  scrollY: 0,
  pageXOffset: 0,
  pageYOffset: 0,
  outerWidth: width,
  outerHeight: height,
  screen: { width, height, availWidth: width, availHeight: height },
  navigator: {
    userAgent: 'canvas-look',
    platform: 'Linux',
    language: 'en-US',
    languages: ['en-US'],
    maxTouchPoints: 0,
    onLine: false,
  },
  location: {
    href: 'about:blank',
    origin: 'null',
    protocol: 'about:',
    host: '',
    hostname: '',
    pathname: 'blank',
    search: '',
    hash: '',
  },
  history: { state: null, length: 1, pushState: nothing, replaceState: nothing, back: nothing },
  setTimeout: (run, delay, ...args) => later(run, delay, args),
  setInterval: (run, delay, ...args) =>
    later(run, Math.max(Number(delay) || 0, 10), args, Math.max(Number(delay) || 0, 10)),
  clearTimeout: cancel,
  clearInterval: cancel,
  requestAnimationFrame: (run) => later(() => run(now), 16),
  cancelAnimationFrame: cancel,
  requestIdleCallback: (run) => later(() => run({ didTimeout: false, timeRemaining: () => 10 }), 1),
  cancelIdleCallback: cancel,
  queueMicrotask: (run) => {
    Promise.resolve().then(run).catch(report);
  },
  performance: {
    now: () => now,
    mark: nothing,
    measure: nothing,
    getEntriesByName: () => [],
    timeOrigin: 0,
  },
  // React explains a crash through reportError as well, so what it logs is not repeated.
  console: {
    log: nothing,
    info: nothing,
    debug: nothing,
    warn: nothing,
    error: nothing,
    trace: nothing,
    group: nothing,
    groupEnd: nothing,
  },
  reportError: report,
  matchMedia,
  getComputedStyle: styleOf,
  getSelection: () => null,
  scrollTo: nothing,
  scroll: nothing,
  scrollBy: nothing,
  focus: nothing,
  blur: nothing,
  alert: nothing,
  open: () => null,
  // The network is the one thing a design may ask for and expect to fail.
  fetch: () => {
    gaps.add('network');
    return Promise.reject(new TypeError('Failed to fetch'));
  },
  crypto: {
    getRandomValues(list) {
      for (let i = 0; i < list.length; i++) list[i] = Math.floor(Math.random() * 2 ** 32);
      return list;
    },
    randomUUID: () =>
      'xxxxxxxx-xxxx-4xxx-8xxx-xxxxxxxxxxxx'.replace(/x/g, () =>
        Math.floor(Math.random() * 16).toString(16),
      ),
  },
  DOMParser: window.DOMParser,
  ResizeObserver,
  IntersectionObserver,
  Event: window.Event,
  CustomEvent: window.CustomEvent,
  EventTarget: window.EventTarget,
  NodeFilter: {
    SHOW_ALL: -1,
    SHOW_ELEMENT: 1,
    SHOW_TEXT: 4,
    FILTER_ACCEPT: 1,
    FILTER_REJECT: 2,
    FILTER_SKIP: 3,
  },
});
// The same numbers every time, so that a design with random parts gives the same picture.
let seed = 0x2f6e2b1;
Math.random = () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 2 ** 32;
};
G.MessageChannel = class {
  constructor() {
    const port = () => {
      const p = new window.EventTarget();
      p.start = p.close = nothing;
      p.postMessage = (data) =>
        later(() => {
          const event = Object.assign(new window.Event('message'), { data });
          p.other.onmessage?.(event);
          p.other.dispatchEvent(event);
        });
      return p;
    };
    [this.port1, this.port2] = [port(), port()];
    [this.port1.other, this.port2.other] = [this.port2, this.port1];
  }
};
class MutationObserver {
  observe() {}
  disconnect() {}
  takeRecords() {
    return [];
  }
}
G.MutationObserver = MutationObserver;
G.CSS = {
  supports: () => true,
  escape: (text) => String(text).replace(/[^\w-]/g, (c) => `\\${c}`),
};
for (const name of [
  'UIEvent',
  'MouseEvent',
  'PointerEvent',
  'KeyboardEvent',
  'FocusEvent',
  'InputEvent',
  'TouchEvent',
  'WheelEvent',
  'AnimationEvent',
  'TransitionEvent',
])
  G[name] = window[name] ?? class extends window.Event {};
const listeners = new window.EventTarget();
for (const name of ['addEventListener', 'removeEventListener', 'dispatchEvent'])
  G[name] = listeners[name].bind(listeners);
G.localStorage = G.sessionStorage = {
  getItem: () => null,
  setItem: nothing,
  removeItem: nothing,
  clear: nothing,
  key: () => null,
  length: 0,
};
document.fonts = {
  ready: Promise.resolve(),
  addEventListener: nothing,
  removeEventListener: nothing,
  check: () => true,
  load: () => Promise.resolve([]),
};
document.hasFocus = () => true;
// React takes a page without this for a very old browser.
document.oninput = null;
Object.defineProperty(document, 'visibilityState', { value: 'visible' });

// Constructors to test against. linkedom's own cannot be tested or read as a browser's can.
const owner = (object, key) => {
  while (object && !Object.getOwnPropertyDescriptor(object, key))
    object = Object.getPrototypeOf(object);
  return object;
};
const sample = document.createElement('div');
const element = owner(sample, 'getAttribute');
const node = owner(sample, 'parentNode');
const kind = (base, getters, test) => {
  const C = function () {};
  C.prototype = Object.create(base);
  for (const key of getters)
    Object.defineProperty(C.prototype, key, {
      configurable: true,
      get() {
        return this[key];
      },
    });
  Object.defineProperty(C, Symbol.hasInstance, { value: test });
  return C;
};
const isElement = (o) => !!o && o.nodeType === 1;
G.Node = kind(
  node,
  ['nodeType', 'parentNode', 'parentElement', 'isConnected'],
  (o) => !!o && typeof o.nodeType === 'number',
);
Object.assign(G.Node, {
  ELEMENT_NODE: 1,
  TEXT_NODE: 3,
  COMMENT_NODE: 8,
  DOCUMENT_NODE: 9,
  DOCUMENT_FRAGMENT_NODE: 11,
  DOCUMENT_POSITION_PRECEDING: 2,
  DOCUMENT_POSITION_FOLLOWING: 4,
});
G.Element = kind(element, ['localName', 'firstElementChild', 'nextElementSibling'], isElement);
const isSvg = (o) => isElement(o) && 'ownerSVGElement' in o;
G.SVGElement = kind(element, [], isSvg);
G.HTMLElement = kind(element, [], (o) => isElement(o) && !isSvg(o));
for (const [name, tags] of Object.entries({
  Input: 'INPUT',
  Button: 'BUTTON',
  Form: 'FORM',
  TextArea: 'TEXTAREA',
  Select: 'SELECT',
  Option: 'OPTION',
  IFrame: 'IFRAME',
  Canvas: 'CANVAS',
  Image: 'IMG',
  Div: 'DIV',
  Span: 'SPAN',
  Anchor: 'A',
  Label: 'LABEL',
  Video: 'VIDEO',
  Table: 'TABLE',
  Dialog: 'DIALOG',
})) {
  G[`HTML${name}Element`] = kind(element, [], (o) => isElement(o) && tag(o) === tags);
}
G.HTMLInputElement.prototype = Object.create(element, {
  value: {
    configurable: true,
    set(v) {
      this.value = v;
    },
    get() {
      return this.value;
    },
  },
  checked: {
    configurable: true,
    set(v) {
      this.checked = v;
    },
    get() {
      return this.checked;
    },
  },
});
for (const name of ['TextArea', 'Select'])
  Object.defineProperty(G[`HTML${name}Element`].prototype, 'value', {
    configurable: true,
    get() {
      return this.value;
    },
    set(v) {
      this.value = v;
    },
  });
G.DocumentFragment = function () {
  return document.createDocumentFragment();
};
Object.defineProperty(G.DocumentFragment, Symbol.hasInstance, {
  value: (o) => !!o && o.nodeType === 11,
});
G.ShadowRoot = class {};
G.Image = function () {
  return document.createElement('img');
};
G.DOMRect = class {
  constructor(x = 0, y = 0, w = 0, h = 0) {
    Object.assign(this, {
      x,
      y,
      width: w,
      height: h,
      left: x,
      top: y,
      right: x + w,
      bottom: y + h,
    });
  }
  toJSON() {
    return { ...this };
  }
};

// What a browser keeps on elements and linkedom does not.
const values = new WeakMap();
const state = (el) => {
  let s = values.get(el);
  if (!s) values.set(el, (s = {}));
  return s;
};
const define = (key, descriptor) => {
  Object.defineProperty(element, key, { configurable: true, ...descriptor });
  // linkedom gives HTML elements a few of their own, which would come first.
  const at = owner(sample, key);
  if (at !== element) delete at[key];
};
define('getBoundingClientRect', {
  value() {
    return rect(this);
  },
  writable: true,
});
define('getClientRects', {
  value() {
    return [rect(this)];
  },
  writable: true,
});
for (const [key, at] of Object.entries({
  offsetWidth: 4,
  offsetHeight: 5,
  clientWidth: 6,
  clientHeight: 7,
  scrollWidth: 6,
  scrollHeight: 7,
}))
  define(key, {
    get() {
      return Math.round(place(this)[at]);
    },
  });
define('offsetLeft', {
  get() {
    return rect(this).left - (this.parentElement ? rect(this.parentElement).left : 0);
  },
});
define('offsetTop', {
  get() {
    return rect(this).top - (this.parentElement ? rect(this.parentElement).top : 0);
  },
});
define('offsetParent', {
  get() {
    return this.parentElement;
  },
});
for (const key of ['scrollTop', 'scrollLeft'])
  define(key, {
    get() {
      return 0;
    },
    set() {},
  });
for (const key of [
  'scrollIntoView',
  'scrollTo',
  'scrollBy',
  'setPointerCapture',
  'releasePointerCapture',
  'select',
  'setSelectionRange',
  'setCustomValidity',
  'getAnimations',
  'animate',
]) {
  define(key, {
    value:
      key === 'getAnimations'
        ? () => []
        : key === 'animate'
          ? () => ({
              finished: Promise.resolve(),
              cancel: nothing,
              finish: nothing,
              addEventListener: nothing,
            })
          : nothing,
    writable: true,
  });
}
define('hasPointerCapture', { value: () => false, writable: true });
define('checkValidity', { value: () => true, writable: true });
define('getBBox', {
  value() {
    const b = rect(this);
    return { x: 0, y: 0, width: b.width, height: b.height };
  },
  writable: true,
});
define('getComputedTextLength', {
  value() {
    return String(this.textContent).length * 7;
  },
  writable: true,
});
define('getTotalLength', { value: () => 0, writable: true });
// linkedom reads markup given to an <svg> as HTML, where <path/> stays open.
const markup = Object.getOwnPropertyDescriptor(owner(sample, 'innerHTML'), 'innerHTML');
define('innerHTML', {
  get: markup.get,
  set(text) {
    version++;
    markup.set.call(
      this,
      isSvg(this)
        ? String(text).replace(/<([\w:-]+)((?:"[^"]*"|'[^']*'|[^"'>])*?)\/>/g, '<$1$2></$1>')
        : text,
    );
  },
});
// Popovers and dialogs. The attributes are what the base styles in src/css.rs look for.
const flag = (name, attribute, on) =>
  define(name, {
    value() {
      if (on) this.setAttribute(attribute, '');
      else this.removeAttribute(attribute);
    },
    writable: true,
  });
flag('showPopover', 'data-look-open', true);
flag('hidePopover', 'data-look-open', false);
define('togglePopover', {
  value(on = !this.hasAttribute('data-look-open')) {
    if (on) this.showPopover();
    else this.hidePopover();
    return on;
  },
  writable: true,
});
flag('show', 'open', true);
define('showModal', {
  value() {
    this.setAttribute('open', '');
    this.setAttribute('data-look-modal', '');
    gaps.add('::backdrop');
  },
  writable: true,
});
define('close', {
  value(value) {
    if (!this.hasAttribute('open')) return;
    if (value !== undefined) this.returnValue = value;
    this.removeAttribute('open');
    this.removeAttribute('data-look-modal');
    later(() => this.dispatchEvent(new window.Event('close')));
  },
  writable: true,
});
define('open', {
  get() {
    return this.hasAttribute('open');
  },
  set(on) {
    this.toggleAttribute('open', !!on);
  },
});
const FOCUSABLE =
  'button, input:not([type=hidden]), select, textarea, a[href], summary, iframe, [contenteditable], [tabindex]';
const focusable = (el) =>
  el.matches(FOCUSABLE) &&
  !(el.hasAttribute('disabled') && el.matches('button, input, select, textarea'));
define('tabIndex', {
  get() {
    const own = parseInt(this.getAttribute('tabindex'), 10);
    return Number.isNaN(own) ? (this.matches(FOCUSABLE) ? 0 : -1) : own;
  },
  set(at) {
    this.setAttribute('tabindex', at);
  },
});
let active = null;
define('focus', {
  value() {
    if (active === this || !focusable(this)) return;
    active?.blur();
    // eslint-disable-next-line @typescript-eslint/no-this-alias -- the document has one active element
    active = this;
    this.setAttribute('data-look-focus', '');
    this.dispatchEvent(new window.Event('focus'));
    this.dispatchEvent(new window.Event('focusin', { bubbles: true }));
  },
  writable: true,
});
define('blur', {
  value() {
    if (active !== this) return;
    active = null;
    this.removeAttribute('data-look-focus');
    this.dispatchEvent(new window.Event('blur'));
    this.dispatchEvent(new window.Event('focusout', { bubbles: true }));
  },
  writable: true,
});
// The selectors linkedom does not know: some are attributes here, and any other matches nothing.
const known = (selector) =>
  String(selector)
    .replace(/:focus-within/g, ':is([data-look-focus], :has([data-look-focus]))')
    .replace(/:focus(-visible)?(?![\w-])/g, '[data-look-focus]')
    .replace(/:popover-open/g, '[data-look-open]')
    .replace(/:modal/g, '[data-look-modal]');
for (const from of [sample, document, document.createDocumentFragment()])
  for (const [key, none] of [
    ['matches', () => false],
    ['closest', () => null],
    ['querySelector', () => null],
    ['querySelectorAll', () => []],
  ]) {
    const at = owner(from, key);
    const old = at?.[key];
    if (typeof old !== 'function' || old.look) continue;
    const value = function (selector) {
      try {
        return old.call(this, known(selector));
      } catch {
        return none();
      }
    };
    value.look = true;
    Object.defineProperty(at, key, { configurable: true, writable: true, value });
  }
// Styles a design adds itself, as text or a rule at a time.
class CSSStyleSheet {
  constructor() {
    this.cssRules = [];
  }
  get rules() {
    return this.cssRules;
  }
  insertRule(cssText, at = 0) {
    version++;
    this.cssRules.splice(at, 0, { cssText });
    return at;
  }
  deleteRule(at) {
    version++;
    this.cssRules.splice(at, 1);
  }
  replaceSync(cssText) {
    version++;
    this.cssRules = [{ cssText }];
  }
  replace(cssText) {
    this.replaceSync(cssText);
    return Promise.resolve(this);
  }
}
G.CSSStyleSheet = CSSStyleSheet;
document.adoptedStyleSheets = [];
Object.defineProperty(Object.getPrototypeOf(document.createElement('style')), 'sheet', {
  configurable: true,
  get() {
    const s = state(this);
    if (!s.sheet) Object.assign((s.sheet = new CSSStyleSheet()), { ownerNode: this });
    return s.sheet;
  },
});
Object.defineProperty(document, 'styleSheets', {
  configurable: true,
  get: () => [...document.querySelectorAll('style')].map((el) => el.sheet),
});
function styles() {
  const rules = (sheet) => sheet.cssRules.map((rule) => rule.cssText).join('\n');
  return [
    ...[...document.querySelectorAll('style')].map((el) => `${el.textContent}\n${rules(el.sheet)}`),
    ...document.adoptedStyleSheets.map(rules),
  ]
    .filter((css) => css.trim())
    .join('\n');
}
Object.defineProperty(document, 'activeElement', {
  configurable: true,
  get: () => (active?.isConnected ? active : document.body),
});
const options = (select) => [...select.querySelectorAll('option')];
const optionValue = (option) => option.getAttribute('value') ?? option.textContent.trim();
const chosen = (select) =>
  options(select).find((o) => state(o).selected ?? o.hasAttribute('selected')) ??
  options(select).find((o) => !o.hasAttribute('disabled'));
const optionProto = Object.getPrototypeOf(document.createElement('option'));
Object.defineProperty(optionProto, 'selected', {
  configurable: true,
  get() {
    const select = this.closest('select');
    return select && !select.hasAttribute('multiple')
      ? chosen(select) === this
      : !!state(this).selected;
  },
  set(v) {
    version++;
    const select = this.closest('select');
    if (v && select && !select.hasAttribute('multiple'))
      for (const o of options(select)) state(o).selected = false;
    state(this).selected = !!v;
  },
});
Object.defineProperty(optionProto, 'value', {
  configurable: true,
  get() {
    return optionValue(this);
  },
  set(v) {
    this.setAttribute('value', v);
  },
});
Object.defineProperty(Object.getPrototypeOf(document.createElement('select')), 'value', {
  configurable: true,
  get() {
    const o = chosen(this);
    return o ? optionValue(o) : '';
  },
  set(v) {
    version++;
    for (const o of options(this)) state(o).selected = optionValue(o) === String(v);
  },
});
for (const name of ['input', 'textarea']) {
  const proto = Object.getPrototypeOf(document.createElement(name));
  if (proto === element) continue;
  Object.defineProperty(proto, 'value', {
    configurable: true,
    get() {
      return (
        state(this).value ??
        (name === 'textarea'
          ? (this.defaultValue ?? this.textContent)
          : (this.getAttribute('value') ?? ''))
      );
    },
    set(v) {
      version++;
      state(this).value = String(v ?? '');
    },
  });
  if (name === 'textarea')
    Object.defineProperty(proto, 'defaultValue', {
      configurable: true,
      get() {
        return this.textContent;
      },
      set(v) {
        this.textContent = String(v ?? '');
      },
    });
  if (name === 'input')
    Object.defineProperty(proto, 'checked', {
      configurable: true,
      get() {
        return state(this).checked ?? this.hasAttribute('checked');
      },
      set(v) {
        version++;
        state(this).checked = !!v;
      },
    });
}
Object.getPrototypeOf(document.createElement('canvas')).getContext = () => pen;

// Images. A file of the design or a `data:` address loads, and nothing else is there to load.
const natural = new Map();
function naturalSize(src) {
  if (!natural.has(src)) {
    let data = '';
    try {
      const [, base64, body] = /^data:[^,]*?(;base64)?,(.*)$/s.exec(src) ?? [];
      if (body)
        data = base64 ? body : G.btoa(G.unescape(encodeURIComponent(decodeURIComponent(body))));
    } catch {
      // An address that cannot be read is an image that does not load.
    }
    const size = G.__natural_size(src, data);
    natural.set(src, size ? size.split(' ').map(Number) : null);
  }
  return natural.get(src);
}
const img = Object.getPrototypeOf(document.createElement('img'));
const source = (el) => el.getAttribute('src') ?? '';
for (const [key, get] of Object.entries({
  naturalWidth: (el) => Math.round(naturalSize(source(el))?.[0] ?? 0),
  naturalHeight: (el) => Math.round(naturalSize(source(el))?.[1] ?? 0),
  complete: (el) => !state(el).loading,
  currentSrc: source,
}))
  Object.defineProperty(img, key, {
    configurable: true,
    get() {
      return get(this);
    },
  });
img.decode = function () {
  return naturalSize(source(this))
    ? Promise.resolve()
    : Promise.reject(new Error('The image cannot be decoded.'));
};
function load(el) {
  const src = source(el);
  cancel(state(el).loading);
  state(el).loading = later(() => {
    state(el).loading = 0;
    const loaded = !!naturalSize(src);
    if (!loaded && src && !src.startsWith('data:')) gaps.add(`file ${src}`);
    el.dispatchEvent(new window.Event(loaded ? 'load' : 'error'));
  });
}

// Every change to the document makes the last layout old.
for (const [proto, keys] of [
  [node, ['appendChild', 'insertBefore', 'removeChild', 'replaceChild']],
  [
    element,
    [
      'setAttribute',
      'removeAttribute',
      'setAttributeNS',
      'toggleAttribute',
      'append',
      'prepend',
      'remove',
      'replaceChildren',
      'insertAdjacentElement',
    ],
  ],
]) {
  for (const key of keys) {
    const at = owner(proto, key) ?? owner(sample, key);
    const old = at?.[key];
    if (typeof old === 'function')
      Object.defineProperty(at, key, {
        configurable: true,
        writable: true,
        value(...args) {
          version++;
          const result = old.apply(this, args);
          if (key === 'setAttribute' && args[0] === 'src' && tag(this) === 'IMG') load(this);
          return result;
        },
      });
  }
}

// Text, classes and inline styles change through properties and objects of their own.
const text = document.createTextNode('');
for (const [from, key] of [
  [text, 'data'],
  [text, 'nodeValue'],
  [text, 'textContent'],
  [sample, 'textContent'],
  [sample, 'className'],
  [sample, 'id'],
]) {
  const at = owner(from, key);
  const old = at && Object.getOwnPropertyDescriptor(at, key);
  if (!old?.set) continue;
  Object.defineProperty(at, key, {
    ...old,
    set(value) {
      version++;
      old.set.call(this, value);
    },
  });
}
const tokens = owner(sample.classList, 'toggle');
for (const key of ['add', 'remove', 'toggle', 'replace']) {
  const old = tokens[key];
  tokens[key] = function (...args) {
    version++;
    return old.apply(this, args);
  };
}
const inline = new WeakMap();
// The one style with another name in scripts, which linkedom would write as it is.
const plain = (key) => (key === 'cssFloat' ? 'float' : key);
for (const from of [sample, document.createElementNS('http://www.w3.org/2000/svg', 'g')]) {
  const at = owner(from, 'style');
  const old = Object.getOwnPropertyDescriptor(at, 'style');
  if (old.get.look) continue;
  const get = function () {
    const style = old.get.call(this);
    if (!inline.has(style))
      inline.set(
        style,
        new Proxy(style, {
          get(_, key) {
            const value = style[plain(key)];
            if (typeof value !== 'function') return value;
            return (...args) => {
              if (key === 'setProperty' || key === 'removeProperty') version++;
              return value.apply(style, args);
            };
          },
          set(_, key, value) {
            version++;
            style[plain(key)] = value;
            return true;
          },
        }),
      );
    return inline.get(style);
  };
  get.look = true;
  Object.defineProperty(at, 'style', { ...old, get });
}

// The document as the painter reads it. Element for element it is the live one, with the state a
// browser keeps outside the markup written into it, and the parts nobody draws left out.
const escape = (text) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const quote = (text) => String(text).replace(/&/g, '&amp;').replace(/"/g, '&quot;');
const EMPTY = new Set(['AREA', 'BR', 'COL', 'HR', 'IMG', 'INPUT', 'SOURCE', 'WBR']);
// Inputs the painter knows. It draws text only in those, so the others are written as one of them, with
// their own type in `data-look-type`, which is what selectors look at (src/css.rs).
const DRAWN = new Set(['text', 'search', 'checkbox', 'radio', 'range', 'hidden', 'color', 'image']);
const LABELS = {
  submit: 'Submit',
  reset: 'Reset',
  button: '',
  file: 'Choose File  No file chosen',
};
const two = (n) => String(n).padStart(2, '0');
function shown(type, value) {
  if (type === 'password') return '•'.repeat(value.length);
  const [, year, month, day] = /^(\d{4})-(\d\d)(?:-(\d\d))?/.exec(value) ?? [];
  const [, hour, minute] = /(\d\d):(\d\d)/.exec(value) ?? [];
  const date = year ? `${month}/${day}/${year}` : 'mm/dd/yyyy';
  const time = hour ? `${two(hour % 12 || 12)}:${minute} ${hour < 12 ? 'AM' : 'PM'}` : '--:-- --';
  switch (type) {
    case 'date':
      return date;
    case 'time':
      return time;
    case 'datetime-local':
      return `${date}, ${time}`;
    case 'month':
      return year
        ? new Intl.DateTimeFormat('en-US', { month: 'long', year: 'numeric' }).format(
            new Date(Number(year), month - 1),
          )
        : '--------- ----';
    case 'week':
      return value.replace(/^(\d+)-W(\d+)$/, 'Week $2, $1') || 'Week --, ----';
    default:
      return value;
  }
}
const share = (el, value, min, max) => {
  const part = Math.min(1, Math.max(0, (value - min) / (max - min || 1)));
  return `--look-part:${part.toFixed(4)};--look-at:${(part * 100).toFixed(2)}%`;
};
function control(el, name, extra) {
  const at = (key, or) => Number(el.getAttribute(key) ?? or);
  const placeholder = el.getAttribute('placeholder');
  if (name === 'TEXTAREA') {
    if (el.value || !placeholder) return { text: el.value };
    extra['data-look-placeholder'] = '';
    return { text: placeholder };
  }
  if (name === 'SELECT') return { text: chosen(el)?.textContent ?? '' };
  if (name === 'PROGRESS' || name === 'METER')
    return { text: '', style: share(el, at('value', 0), at('min', 0), at('max', 1)) };
  if (name !== 'INPUT') return {};
  const type = (el.getAttribute('type') || 'text').toLowerCase();
  if (!DRAWN.has(type)) extra.type = 'text';
  if (type === 'checkbox' || type === 'radio') {
    extra.checked = el.checked ? '' : null;
    if (el.indeterminate) extra['data-look-mixed'] = '';
  } else if (type === 'range') {
    const [min, max] = [at('min', 0), at('max', 100)];
    const value = el.value === '' ? (min + max) / 2 : Number(el.value);
    return { style: share(el, value, min, max) };
  } else if (type === 'color') {
    return { style: `--look-color:${el.value || '#000000'}` };
  } else if (type in LABELS) {
    extra.value = type === 'file' ? LABELS.file : (el.getAttribute('value') ?? LABELS[type]);
    return { style: `--look-size:${(extra.value.length * 0.56 + 1).toFixed(1)}em` };
  } else if (type !== 'hidden' && type !== 'image') {
    extra.value = shown(type, el.value);
    if (!extra.value && placeholder)
      Object.assign(extra, { value: placeholder, 'data-look-placeholder': '' });
  }
  return {};
}
function picture(el) {
  if (el.querySelector('foreignObject, foreignobject')) gaps.add('<foreignObject>');
  for (const image of el.querySelectorAll('image')) {
    const href = image.getAttribute('href') ?? image.getAttribute('xlink:href') ?? '';
    if (!href.startsWith('data:') && !images.includes(href)) gaps.add(`image ${href}`);
  }
  // The number goes in as in `write`.
  return el.outerHTML.replace(/^<svg/i, `<svg alt="${number(el)}"`);
}
function write(el, out) {
  const name = tag(el);
  if (skipped.has(name)) return;
  if (name === 'SVG') {
    out.push(picture(el));
    return;
  }
  if (name === 'CANVAS' || name === 'VIDEO' || name === 'IFRAME')
    gaps.add(`<${name.toLowerCase()}>`);
  // The host can read two attributes of an element, and each means something on only one kind.
  const extra = { [name === 'IMG' ? 'scope' : 'alt']: number(el) };
  if (el.hasAttribute('type')) extra['data-look-type'] = el.getAttribute('type');
  const { text = null, style: own = '' } = control(el, name, extra);
  const style = el.getAttribute('style') ?? '';
  // As src/css.rs does for a stylesheet.
  const still = style
    .replace(/\boverflow(-[xy])?\s*:[^;]*/g, (all) => all.replace(/auto|scroll/g, 'hidden'))
    .replace(/(?<![\w-])(-webkit-transform|transform|--[\w-]+)\s*:[^;"'(]*(\([^;"']*)?/gi, (all) =>
      all.replace(/\btranslate\(([^(),]*)\)/g, 'translateX($1)'),
    )
    .replace(/(?<![\w-])(?!color\s*:)[\w-]+\s*:[^;]*color-mix\([^;]*/gi, (all) =>
      all.replace(/\bcurrentcolor\b/gi, 'var(--look-ink)'),
    );
  const bare = /appearance:\s*none/.test(style) ? '--look-native:none' : '';
  const all = [still, own, bare].filter(Boolean).join(';');
  if (all) extra.style = all;
  out.push('<', el.localName);
  for (const { name: key, value } of el.attributes)
    if (!(key in extra)) out.push(' ', key, '="', quote(value), '"');
  for (const [key, value] of Object.entries(extra))
    if (value !== null) out.push(' ', key, '="', quote(value), '"');
  out.push('>');
  if (EMPTY.has(name)) return;
  const closed = name === 'DETAILS' && !el.hasAttribute('open');
  if (text !== null) out.push(name === 'TEXTAREA' ? '\n' : '', escape(text));
  else if (closed) {
    const summary = [...el.children].find((child) => tag(child) === 'SUMMARY');
    if (summary) write(summary, out);
  } else
    for (const child of el.childNodes) {
      if (child.nodeType === 1) write(child, out);
      else if (child.nodeType === 3) out.push(escape(child.data ?? child.textContent));
    }
  out.push('</', el.localName, '>');
}
const head = () =>
  `<html${[...html.attributes].map((a) => ` ${a.name}="${quote(a.value)}"`).join('')}>`;
function body() {
  const out = [];
  write(document.body, out);
  return out.join('');
}

let told = 0;
let rounds = 0;
export const page = {
  root: document.getElementById('root'),
  report,
  /** When the next thing is due, or -1 when nothing is before `until`. */
  due(until) {
    const at = next()?.at;
    return at <= until ? at : -1;
  },
  /** Move time to the next thing that is due, and do it. */
  turn() {
    const due = next();
    now = due.at;
    if (due.every) due.at = now + due.every;
    else timers.delete(due.id);
    attempt(() => due.run(...due.args));
    // Observers hear about changes now and then, as each time means a layout.
    if (now - told >= (now < 100 ? 16 : 100)) page.tell();
  },
  /** Tell observers what has changed size. True when there was something to tell. */
  tell() {
    told = now;
    let did = false;
    for (const observer of [...watched]) did = observer.tell() || did;
    // A pair of observers that answer each other would go on for ever.
    return did && rounds++ < 50;
  },
  result() {
    return JSON.stringify({
      html: head(),
      body: body(),
      css: styles(),
      empty: !document.getElementById('root').firstChild && document.body.children.length === 1,
      errors,
      gaps: [...gaps],
      locales: [...foreign],
      zones: [...zones],
      names: [...document.querySelectorAll('[data-dc-id]')].map((el) => [
        number(el),
        el.getAttribute('data-dc-id'),
      ]),
      // Only what leads out of the design, as an address that stands by itself.
      leads: [...document.querySelectorAll('a[href]')].flatMap((el) => {
        const to = (el.getAttribute('href') ?? '').trim();
        const named = el.closest('[data-dc-id]')?.getAttribute('data-dc-id') ?? null;
        return /^(https?:\/\/|mailto:|tel:)[^\s]+$/i.test(to) ? [[number(el), named, to]] : [];
      }),
    });
  },
};
