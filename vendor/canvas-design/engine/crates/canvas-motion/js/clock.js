// The clock, the random numbers and the timers that a scene and its libraries find in a render. They
// depend on the time of the frame alone, so a library that makes ids with random numbers, for one, does
// not make a frame different from one render to the next. React keeps the real ones, which it has taken
// by the time this is installed.
import { random } from '../../../../src/motion/scene.ts';

const START = Date.UTC(2000, 0, 1);

/** Put them in place. Answers with a function that sets the time, in seconds. */
export function installClock(G = globalThis) {
  const RealDate = G.Date;
  let time = 0;
  let next = random(0);
  const now = () => START + time * 1000;
  // Called without `new`, a date is a text.
  G.Date = new Proxy(RealDate, {
    construct: (target, given, as) => Reflect.construct(target, given.length ? given : [now()], as),
    apply: () => new RealDate(now()).toString(),
    get: (target, name) => (name === 'now' ? now : Reflect.get(target, name)),
  });
  Object.defineProperty(G, 'performance', {
    value: { now: () => time * 1000, timeOrigin: START, mark() {}, measure() {} },
    configurable: true,
    writable: true,
  });
  G.Math.random = () => next();
  // No time passes while a frame is drawn, so nothing that waits for some comes.
  for (const name of [
    'setTimeout',
    'setInterval',
    'requestAnimationFrame',
    'requestIdleCallback',
  ]) {
    G[name] = () => 0;
    G[name.replace(/^set/, 'clear').replace(/^request/, 'cancel')] = () => {};
  }
  const getRandomValues = (into) => {
    const bytes = new Uint8Array(into.buffer, into.byteOffset, into.byteLength);
    for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(next() * 256);
    return into;
  };
  const randomUUID = () => {
    const bytes = [...getRandomValues(new Uint8Array(16))];
    const hex = bytes.map((byte) => byte.toString(16).padStart(2, '0')).join('');
    return hex.replace(/^(.{8})(.{4}).(.{3}).(.{3})(.*)$/, '$1-$2-4$3-8$4-$5');
  };
  Object.defineProperty(G, 'crypto', {
    value: { getRandomValues, randomUUID },
    configurable: true,
    writable: true,
  });
  return (at) => {
    time = at;
    next = random(at);
  };
}
