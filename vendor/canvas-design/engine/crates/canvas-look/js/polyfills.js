// What a browser has and the bare JavaScript engine does not.
const G = globalThis;
const ABC = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
G.atob ??= (text) => {
  let out = '',
    bits = 0,
    size = 0;
  for (const c of String(text)) {
    const at = ABC.indexOf(c);
    if (at < 0) continue;
    bits = (bits << 6) | at;
    size += 6;
    if (size >= 8) {
      size -= 8;
      out += String.fromCharCode((bits >> size) & 255);
      bits &= (1 << size) - 1;
    }
  }
  return out;
};
G.btoa ??= (text) => {
  let out = '';
  for (let i = 0; i < text.length; i += 3) {
    const [a, b, c] = [text.charCodeAt(i), text.charCodeAt(i + 1), text.charCodeAt(i + 2)];
    const n = (a << 16) | ((b || 0) << 8) | (c || 0);
    out +=
      ABC[n >> 18] +
      ABC[(n >> 12) & 63] +
      (i + 1 < text.length ? ABC[(n >> 6) & 63] : '=') +
      (i + 2 < text.length ? ABC[n & 63] : '=');
  }
  return out;
};
G.structuredClone ??= (value) => {
  const seen = new Map();
  const copy = (from) => {
    if (typeof from === 'function') throw new TypeError('A function could not be cloned.');
    if (typeof from !== 'object' || from === null) return from;
    if (seen.has(from)) return seen.get(from);
    const keep = (to) => (seen.set(from, to), to);
    if (from instanceof Date) return keep(new Date(from.getTime()));
    if (from instanceof RegExp) return keep(new RegExp(from.source, from.flags));
    if (from instanceof ArrayBuffer) return keep(from.slice(0));
    if (ArrayBuffer.isView(from)) return keep(from.slice ? from.slice() : from);
    if (from instanceof Map) {
      const to = keep(new Map());
      for (const [k, v] of from) to.set(copy(k), copy(v));
      return to;
    }
    if (from instanceof Set) {
      const to = keep(new Set());
      for (const v of from) to.add(copy(v));
      return to;
    }
    const error = from instanceof Error;
    const to = keep(Array.isArray(from) ? [] : error ? new from.constructor(from.message) : {});
    for (const key of Object.keys(from)) to[key] = copy(from[key]);
    return to;
  };
  return copy(value);
};
G.TextEncoder ??= class {
  encode(text) {
    return Uint8Array.from(unescape(encodeURIComponent(text)), (c) => c.charCodeAt(0));
  }
};
G.TextDecoder ??= class {
  decode(bytes) {
    return decodeURIComponent(escape(String.fromCharCode(...bytes)));
  }
};
G.AbortController ??= class {
  constructor() {
    const heard = new Set();
    this.signal = {
      aborted: false,
      reason: undefined,
      onabort: null,
      addEventListener: (_, run) => heard.add(run),
      removeEventListener: (_, run) => heard.delete(run),
      throwIfAborted() {
        if (this.aborted) throw this.reason;
      },
    };
    this.abort = (reason = new Error('The operation was aborted.')) => {
      if (this.signal.aborted) return;
      Object.assign(this.signal, { aborted: true, reason });
      const event = { type: 'abort', target: this.signal };
      this.signal.onabort?.(event);
      for (const run of heard) (run.handleEvent ?? run).call(run, event);
    };
  }
};
G.Blob ??= class {
  constructor(parts = [], { type = '' } = {}) {
    Object.assign(this, { type, size: parts.join('').length });
  }
};
G.File ??= class extends G.Blob {
  constructor(parts, name, options) {
    super(parts, options);
    this.name = name;
  }
};
const plus = (text) =>
  decodeURIComponent(text.replace(/\+/g, ' ').replace(/%(?![\da-f]{2})/gi, '%25'));
G.URLSearchParams ??= class {
  constructor(from = '') {
    this.pairs =
      typeof from === 'string'
        ? from
            .replace(/^\?/, '')
            .split('&')
            .filter(Boolean)
            .map((pair) => {
              const [name, ...rest] = pair.split('=');
              return [plus(name), plus(rest.join('='))];
            })
        : [...(from[Symbol.iterator] ? from : Object.entries(from))].map(([k, v]) => [
            String(k),
            String(v),
          ]);
  }
  get size() {
    return this.pairs.length;
  }
  get(name) {
    return this.pairs.find(([k]) => k === name)?.[1] ?? null;
  }
  getAll(name) {
    return this.pairs.filter(([k]) => k === name).map(([, v]) => v);
  }
  has(name) {
    return this.pairs.some(([k]) => k === name);
  }
  append(name, value) {
    this.pairs.push([String(name), String(value)]);
  }
  set(name, value) {
    const at = this.pairs.findIndex(([k]) => k === name);
    if (at < 0) return this.append(name, value);
    this.pairs = this.pairs.filter(([k], i) => k !== name || i === at);
    this.pairs[at][1] = String(value);
  }
  delete(name) {
    this.pairs = this.pairs.filter(([k]) => k !== name);
  }
  sort() {
    this.pairs.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  }
  forEach(run) {
    for (const [k, v] of this.pairs) run(v, k, this);
  }
  *keys() {
    for (const [k] of this.pairs) yield k;
  }
  *values() {
    for (const [, v] of this.pairs) yield v;
  }
  entries() {
    return this.pairs[Symbol.iterator]();
  }
  [Symbol.iterator]() {
    return this.entries();
  }
  toString() {
    const code = (text) => encodeURIComponent(text).replace(/%20/g, '+');
    return this.pairs.map(([k, v]) => `${code(k)}=${code(v)}`).join('&');
  }
};
const PORTS = { 'http:': '80', 'https:': '443', 'ws:': '80', 'wss:': '443' };
G.URL ??= class URL {
  constructor(address, base) {
    const text = String(address).trim();
    const whole =
      /^([a-z][a-z\d+.-]*:)(?:\/\/(?:([^/?#@:]*)(?::([^/?#@]*))?@)?([^/?#:]*)(?::(\d*))?)?([^?#]*)(\?[^#]*)?(#.*)?$/i;
    let parts = whole.exec(text);
    if (!parts) {
      if (base === undefined) throw new TypeError(`Invalid URL: ${text}`);
      const from = new URL(base);
      const start = `${from.protocol}//${from.username ? `${from.username}@` : ''}${from.host}`;
      const folder = from.pathname.replace(/[^/]*$/, '');
      const full = text.startsWith('//')
        ? from.protocol + text
        : text.startsWith('/')
          ? start + text
          : text.startsWith('?')
            ? start + from.pathname + text
            : text.startsWith('#') || !text
              ? start + from.pathname + from.search + text
              : start + folder + text;
      parts = whole.exec(full);
    }
    const [, protocol, username = '', password = '', host = '', port = '', path, search, hash] =
      parts;
    this.protocol = protocol.toLowerCase();
    Object.assign(this, { username, password, hostname: host.toLowerCase() });
    if (this.protocol in PORTS && !host) throw new TypeError(`Invalid URL: ${text}`);
    this.port = port === PORTS[this.protocol] ? '' : port;
    const steps = [];
    if (host || path.startsWith('/')) {
      const given = path.split('/').slice(1);
      given.forEach((step, i) => {
        if (step === '..') steps.pop();
        else if (step !== '.') steps.push(step);
        if (i === given.length - 1 && (step === '..' || step === '.')) steps.push('');
      });
      this.pathname = `/${steps.join('/')}`.replace(/ /g, '%20');
    } else this.pathname = path;
    this.slashes = host || this.protocol === 'file:' ? '//' : '';
    this.hash = hash && hash !== '#' ? hash : '';
    this.searchParams = new G.URLSearchParams(search ?? '');
    this.asked = [search && search !== '?' ? search : '', this.searchParams.toString()];
  }
  // As written, until the design changes the parameters.
  get search() {
    const text = this.searchParams.toString();
    return text === this.asked[1] ? this.asked[0] : text && `?${text}`;
  }
  set search(text) {
    this.searchParams = new G.URLSearchParams(text);
    this.asked = [text && `?${text.replace(/^\?/, '')}`, this.searchParams.toString()];
  }
  get host() {
    return this.hostname + (this.port && `:${this.port}`);
  }
  get origin() {
    return this.protocol in PORTS ? `${this.protocol}//${this.host}` : 'null';
  }
  get href() {
    const user = this.username && `${this.username}${this.password && `:${this.password}`}@`;
    return (
      this.protocol + this.slashes + user + this.host + this.pathname + this.search + this.hash
    );
  }
  toString() {
    return this.href;
  }
  toJSON() {
    return this.href;
  }
  static canParse(address, base) {
    try {
      return !!new URL(address, base);
    } catch {
      return false;
    }
  }
  static createObjectURL() {
    return '';
  }
  static revokeObjectURL() {}
};
G.process ??= { env: { NODE_ENV: 'production' } };
