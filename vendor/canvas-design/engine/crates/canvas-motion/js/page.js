// What React asks of a browser and a plain JavaScript engine does not have. Nothing here lets time
// pass: a scene is asked for one moment after another, and draws each one at once.
const G = globalThis;
G.window = G;
G.self = G;
G.navigator = { userAgent: 'canvas-motion' };
G.location = { protocol: 'about:', href: 'about:blank' };
G.HTMLIFrameElement = class {};
// React puts off what is not urgent. All that a scene draws is asked for at once, so it never comes.
G.setTimeout = () => 0;
G.clearTimeout = () => {};
G.queueMicrotask ??= (run) => void Promise.resolve().then(run);
const heard = () => {};
G.addEventListener = heard;
G.removeEventListener = heard;
G.reportError = (error) => {
  throw error;
};
G.console ??= { log: heard, warn: heard, error: heard, info: heard, debug: heard };
