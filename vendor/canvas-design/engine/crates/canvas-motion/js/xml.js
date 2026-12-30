// Writes what the scene drew as XML, which is what the engine reads. The small DOM writes HTML, where
// `<br>` has no end and an `&` can stand by itself.

const NAMES = 'xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"';
/** Around the elements to measure. No scene has ids like these. */
export const MEASURED = 'canvas-motion-measured-';
const GEOMETRY = ['d', 'points', 'x', 'y', 'width', 'height', 'rx', 'ry', 'r', 'cx', 'cy'].concat([
  'x1',
  'y1',
  'x2',
  'y2',
]);

const MARKS = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' };
const safe = (text) =>
  String(text)
    // XML has no way to write these.
    // eslint-disable-next-line no-control-regex
    .replace(/[\0-\x08\x0b\x0c\x0e-\x1f\ufffe\uffff]/g, '')
    .replace(/[&<>"]/g, (mark) => MARKS[mark]);

const list = (pairs) => pairs.map(([name, value]) => ` ${name}="${safe(value)}"`).join('');

const pairsOf = (node) => [...node.attributes].map(({ name, value }) => [name, value]);
/** Add to a style. Later in the text wins. */
const styled = (pairs, more) => [
  ...pairs.filter(([name]) => name !== 'style'),
  ['style', `${pairs.find(([name]) => name === 'style')?.[1] ?? ''}; ${more}`],
];

/**
 * A blur as a filter of its own. The engine keeps `blur()` within one and a half times the box of the
 * element, which cuts the edges off a line of text, and leaves it out for a line without a height.
 */
function blurred(node, pairs) {
  const found = /^(.*)blur\(([\d.]+)px\)$/.exec(node.style?.getPropertyValue('filter') ?? '');
  if (!found) return ['', pairs];
  const [, others, radius] = found;
  const id = `canvas-motion-blur-${radius}`;
  const filter =
    `<filter id="${id}" filterUnits="userSpaceOnUse" x="-100000" y="-100000" width="200000" ` +
    `height="200000" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="${radius}"/>` +
    '</filter>';
  return [filter, styled(pairs, `filter: ${others}url(#${id})`)];
}

/** The drawing, or nothing for what only a browser can show. `measured` holds elements to measure. */
function write(node, measured) {
  if (node.nodeType === 3 || node.nodeType === 4) return safe(node.data);
  if (node.nodeType !== 1) return '';
  const number = measured?.get(node);
  if (number === undefined) return element(node, pairsOf(node), measured);
  // A box is without the transform of the element itself, so that goes on the group around it.
  const css = node.style?.getPropertyValue('transform');
  const own = css || node.getAttribute('transform');
  const pairs = pairsOf(node).filter(([name]) => name !== 'transform');
  const inside = element(node, css ? styled(pairs, 'transform: none') : pairs, measured);
  return `<g id="${MEASURED}${number}"${own ? list([['transform', own]]) : ''}>${inside}</g>`;
}

const BLANK =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';
/** The box of a picture is the one it is given, however much of that the picture fills. */
const sized = (node) =>
  node.localName === 'image' &&
  ['width', 'height'].every((name) => Number(node.getAttribute(name) ?? NaN) >= 0);

function element(node, pairs, measured) {
  const name = node.localName;
  if (measured && sized(node)) {
    const own = pairs.filter(
      ([name]) => !['href', 'xlink:href', 'preserveAspectRatio'].includes(name),
    );
    return `<image${list([...own, ['preserveAspectRatio', 'none'], ['href', BLANK]])}/>`;
  }
  const [filter, all] = measured ? ['', pairs] : blurred(node, pairs);
  const inside =
    name === 'foreignObject' ? '' : [...node.childNodes].map((it) => write(it, measured)).join('');
  return `${filter}<${name}${list(all)}>${inside}</${name}>`;
}

/** What is in these is not a part of the picture itself, and has no box there. */
const APART = 'mask, clipPath, defs, symbol, pattern, marker';

const SIZES = /^\s*(font|text|letter|word|stroke-width)/;

/** An element by itself, with what it has from the elements around it that decides its size. */
function apart(node, number) {
  let text = write(node, new Map([[node, number]]));
  for (let at = node.parentElement; at && at.localName !== 'svg'; at = at.parentElement) {
    const sizes = pairsOf(at).filter(([name]) => SIZES.test(name));
    const style = (at.getAttribute('style') ?? '').split(';').filter((one) => SIZES.test(one));
    if (style.length) sizes.push(['style', style.join(';')]);
    if (sizes.length) text = `<g${list(sizes)}>${text}</g>`;
  }
  return text;
}

/** The whole frame as a document. */
export function document(svg, measured) {
  const hidden = [...(measured ?? [])].filter(([node]) => node.closest(APART));
  const shown = measured && new Map([...measured].filter(([node]) => !node.closest(APART)));
  const inside = [...svg.childNodes].map((it) => write(it, shown)).join('');
  const more = hidden.map(([node, number]) => apart(node, number)).join('');
  const pairs = pairsOf(svg).filter(([name]) => name !== 'xmlns');
  return `<svg ${NAMES}${list(pairs)}>${inside}${more}</svg>`;
}

/** The form of a shape by itself, as the start of an element. */
export function outline(shape) {
  const names = GEOMETRY.filter((name) => shape.hasAttribute(name));
  return `<${shape.localName}${list(names.map((name) => [name, shape.getAttribute(name)]))}`;
}

/** Only the outlines, since one in a mask or a clip is not a part of the picture itself. */
export function outlines(svg, forms) {
  const copies = forms.map((form, i) => `${form} id="${MEASURED}${i}" fill="none" stroke="#000"/>`);
  return `<svg ${NAMES} viewBox="${safe(svg.getAttribute('viewBox'))}">${copies.join('')}</svg>`;
}
