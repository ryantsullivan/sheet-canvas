// Chromium draws a film beside the page, on a surface of its own, and a screenshot can catch the picture
// before. So in a render the picture of a film is a background of its element, which is a part of the page.

/** What the scene had set on each film, and the address of our picture. */
const shown = new Map();

/** Give the films back what the scene had set, before it draws again. */
export function release() {
  for (const [film, { own, address }] of shown) {
    film.style.cssText = own;
    URL.revokeObjectURL(address);
  }
  shown.clear();
}

/** Show the picture that each film is at. */
export async function show(svg) {
  await Promise.all([...svg.querySelectorAll('video')].map(showOne));
}

async function showOne(film) {
  const [width, height] = [film.videoWidth, film.videoHeight];
  if (!width || film.readyState < film.HAVE_CURRENT_DATA) return;
  const canvas = new OffscreenCanvas(width, height);
  canvas.getContext('2d').drawImage(film, 0, 0, width, height);
  let picture;
  try {
    picture = await canvas.convertToBlob();
  } catch {
    // A page may not read a film from somewhere else. It stays as it is.
    return;
  }
  const address = URL.createObjectURL(picture);
  const image = new Image();
  image.src = address;
  await image.decode();

  const look = getComputedStyle(film);
  const padding = (...sides) =>
    sides.reduce((sum, side) => sum + parseFloat(look[`padding${side}`]), 0);
  const small =
    width <= film.clientWidth - padding('Left', 'Right') &&
    height <= film.clientHeight - padding('Top', 'Bottom');
  const sizes = { contain: 'contain', cover: 'cover', none: 'auto', fill: '100% 100%' };
  const ours = {
    'background-image': `url("${address}")`,
    'background-position': look.objectPosition,
    'background-size': sizes[look.objectFit] ?? (small ? 'auto' : 'contain'),
    'background-repeat': 'no-repeat',
    'background-origin': 'content-box',
    'background-clip': 'content-box',
    'background-attachment': 'scroll',
    'background-blend-mode': 'normal',
  };
  // In front of the backgrounds that the scene gave it. A short list starts again from its first.
  const count = list(look.backgroundImage).length;
  const set = Object.entries(ours).map(([name, value]) => {
    const theirs = list(look.getPropertyValue(name));
    const all = Array.from({ length: count }, (_, i) => theirs[i % theirs.length]);
    return [name, [value, ...all].join(', ')];
  });
  // And the film itself out of its box.
  set.push(['object-position', '-100000px 0px'], ['transition', 'none']);
  shown.set(film, { own: film.style.cssText, address });
  for (const [name, value] of set) film.style.setProperty(name, value, 'important');
}

/** The parts of a list in a style. A gradient and an address can have commas of their own. */
function list(text) {
  const parts = [''];
  let depth = 0;
  for (const part of text.split(/("(?:[^"\\]|\\.)*"|[(),])/)) {
    if (part === ',' && depth === 0) {
      parts.push('');
      continue;
    }
    if (part === '(') depth++;
    if (part === ')') depth--;
    parts[parts.length - 1] += part;
  }
  return parts.map((part) => part.trim());
}
