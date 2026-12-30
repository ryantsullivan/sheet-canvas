// Reads the transforms that a scene gives its own SVG elements in a style, so that the stage can move
// them too. CSS and SVG write the same functions with other units, and both know `matrix()`.

export type Matrix = readonly [number, number, number, number, number, number];

const SAME: Matrix = [1, 0, 0, 1, 0, 0];

const times = (m: Matrix, n: Matrix): Matrix => [
  m[0] * n[0] + m[2] * n[1],
  m[1] * n[0] + m[3] * n[1],
  m[0] * n[2] + m[2] * n[3],
  m[1] * n[2] + m[3] * n[3],
  m[0] * n[4] + m[2] * n[5] + m[4],
  m[1] * n[4] + m[3] * n[5] + m[5],
];

/** All of them, the first one outermost. */
export const chain = (...all: Matrix[]): Matrix => all.reduce(times, SAME);

const DEGREES: Readonly<Record<string, number>> = {
  '': 1,
  deg: 1,
  grad: 0.9,
  rad: 180 / Math.PI,
  turn: 360,
};

const quantity = (text: string | undefined) => {
  const found = /^([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)([a-z%]*)$/i.exec(text ?? '');
  return found && { value: Number(found[1]), unit: found[2]!.toLowerCase() };
};

/** A length in pixels, or null. `whole` is what a percentage is of. */
function pixels(text: string | undefined, whole: number): number | null {
  const given = quantity(text);
  if (given?.unit === '' || given?.unit === 'px') return given.value;
  return given?.unit === '%' ? (given.value / 100) * whole : null;
}

function step(name: string, given: readonly string[], [width, height]: Whole): Matrix | null {
  const plain = given.map((text) => {
    const { value, unit } = quantity(text) ?? { value: NaN, unit: '' };
    return unit === '%' ? value / 100 : unit ? NaN : value;
  });
  const angles = given.map((text) => {
    const { value, unit } = quantity(text) ?? { value: NaN, unit: '' };
    return (value * (DEGREES[unit] ?? NaN) * Math.PI) / 180;
  });
  const [x = NaN, y] = plain;
  const [angle = NaN, other = 0] = angles;
  switch (name) {
    case 'matrix':
      return plain.length === 6 ? (plain as unknown as Matrix) : null;
    case 'translate':
      return [1, 0, 0, 1, pixels(given[0], width) ?? NaN, pixels(given[1] ?? '0', height) ?? NaN];
    case 'translatex':
      return [1, 0, 0, 1, pixels(given[0], width) ?? NaN, 0];
    case 'translatey':
      return [1, 0, 0, 1, 0, pixels(given[0], height) ?? NaN];
    case 'scale':
      return [x, 0, 0, y ?? x, 0, 0];
    case 'scalex':
      return [x, 0, 0, 1, 0, 0];
    case 'scaley':
      return [1, 0, 0, x, 0, 0];
    case 'rotate': {
      const [cos, sin] = [Math.cos(angle), Math.sin(angle)];
      const turn: Matrix = [cos, sin, -sin, cos, 0, 0];
      if (given.length < 3) return turn;
      const [aboutX, aboutY] = [plain[1]!, plain[2]!];
      return times(times([1, 0, 0, 1, aboutX, aboutY], turn), [1, 0, 0, 1, -aboutX, -aboutY]);
    }
    case 'skew':
      return [1, Math.tan(other), Math.tan(angle), 1, 0, 0];
    case 'skewx':
      return [1, 0, Math.tan(angle), 1, 0, 0];
    case 'skewy':
      return [1, Math.tan(angle), 0, 1, 0, 0];
    default:
      return null;
  }
}

type Whole = readonly [width: number, height: number];

/** What a list of transforms does, or null when it is more than a flat move. */
export function matrixOf(transform: string, whole: Whole): Matrix | null {
  const text = transform.trim();
  if (!text || text === 'none') return SAME;
  let result = SAME;
  const rest = text.replace(
    /([a-z]+)\s*\(([^()]*)\)[\s,]*/gi,
    (_, name: string, inside: string) => {
      const given = inside.split(/[\s,]+/).filter(Boolean);
      result = times(result, step(name.toLowerCase(), given, whole) ?? [NaN, 0, 0, 0, 0, 0]);
      return '';
    },
  );
  return rest || result.some(Number.isNaN) ? null : result;
}

const PLACES: Readonly<Record<string, string>> = {
  left: '0%',
  top: '0%',
  center: '50%',
  right: '100%',
  bottom: '100%',
};

/** The two parts of a `transform-origin`, across and down, with its words as percentages. */
export function originOf(origin: string): [string, string] {
  const words = origin.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const [first = 'center', second = 'center'] = words;
  const turned = /^(top|bottom)$/.test(first) || /^(left|right)$/.test(second);
  const [x, y] = turned ? [second, first] : [first, second];
  return [PLACES[x] ?? x, PLACES[y] ?? y];
}

/** The point that a `transform-origin` names, or null when its units are not known here. */
export function pointOf(origin: string, whole: Whole): readonly [number, number] | null {
  const [across, down] = originOf(origin);
  const [x, y] = [pixels(across, whole[0]), pixels(down, whole[1])];
  return x === null || y === null ? null : [x, y];
}

/** The same transform around a point instead of the corner. */
export const around = (matrix: Matrix, [x, y]: readonly [number, number]): Matrix =>
  chain([1, 0, 0, 1, x, y], matrix, [1, 0, 0, 1, -x, -y]);

/** As both CSS and SVG read it. */
export const written = (matrix: Matrix): string =>
  `matrix(${matrix.map((value) => Math.round(value * 1e6) / 1e6 || 0).join(', ')})`;
