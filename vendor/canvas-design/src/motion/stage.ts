// Puts a timeline onto a drawn scene. The scene is drawn once, as its code says; the stage then moves
// its elements, so a new frame costs a few attributes and not a new drawing.
import { dashesOf, drawnPart } from './dashes';
import { around, chain, matrixOf, originOf, pointOf, written } from './matrix';
import { poseAt, turns, viewAt, type KitMotion, type Posed } from './pose';
import type { Timeline, Track } from './timeline';

export interface Size {
  width: number;
  height: number;
}

/** The box of an element in its own coordinates, before its `transform`. */
export interface Box extends Size {
  x: number;
  y: number;
}

/** What the stage has to know about how things are drawn. A page asks the browser. */
export interface Ruler {
  /** The box of each element, or null for one that draws nothing. */
  boxes(elements: readonly Element[]): (Box | null)[];
  /** The length of the outline of each shape. */
  lengths(shapes: readonly Element[]): number[];
  /** Set when what draws the scene does not know CSS transforms, but only plain matrices. */
  plain?: boolean;
}

type Styled = Element & { style: CSSStyleDeclaration };

const SHAPES = 'path,line,polyline,polygon,circle,ellipse,rect';
const HTML = 'http://www.w3.org/1999/xhtml';

/** Whether CSS lays it out: HTML, and an `<svg>` in it. Everything else has its place in a drawing. */
const inPage = (element: Element) =>
  element.namespaceURI === HTML ||
  (element.localName === 'svg' &&
    !element.parentElement?.closest('svg, foreignObject')?.matches('svg'));

/** Marks an element that the camera does not move. */
export const FIXED = 'data-fixed';

/** What a browser throws for an element that it does not render. */
const orElse = <Answer>(ask: () => Answer, otherwise: Answer): Answer => {
  try {
    return ask();
  } catch {
    return otherwise;
  }
};

export const browserRuler: Ruler = {
  boxes: (elements) =>
    elements.map((element) => {
      const box = orElse(() => (element as SVGGraphicsElement).getBBox(), null);
      if (!box || !(box.width || box.height)) return null;
      return { x: box.x, y: box.y, width: box.width, height: box.height };
    }),
  lengths: (shapes) =>
    shapes.map((shape) => orElse(() => (shape as SVGGeometryElement).getTotalLength(), 0)),
};

/** One element that a track moves. */
interface Part {
  element: Styled;
  track: Track;
  copy: number;
  html: boolean;
  box: Box | null;
  /** Its shapes and how long their outlines are, when the track draws them. */
  lines: { shape: Styled; length: number }[];
}

const rounded = (value: number, parts: number) => Math.round(value * parts) / parts || 0;
/** Whole thousandths: enough for a pixel, and the same text from every JavaScript engine. */
const short = (value: number) => rounded(value, 1000);
/** Millionths, for what is multiplied by a place on the frame. */
const fine = (value: number) => rounded(value, 1e6);

export class Stage {
  private parts: Part[] = [];
  private fixed: Styled[] = [];
  /**
   * SVG elements that say in their style how or around what they are placed, which counts before the
   * attribute, and the box that the percentages are of.
   */
  private placed = new Map<Styled, Box>();
  /** What each element had before the stage changed it, to put back before the scene draws again. */
  private before = new Map<Styled, Map<string, Change>>();

  constructor(
    private readonly view: Element,
    private readonly size: Size,
    private timeline: Timeline,
    private readonly kit: KitMotion,
    private readonly ruler: Ruler,
  ) {}

  setTimeline(timeline: Timeline): void {
    this.release();
    this.timeline = timeline;
  }

  /** Put every element back as the scene drew it, and keep what the scene has changed since. */
  release(): void {
    for (const [element, changes] of this.before) {
      for (const [name, change] of changes) {
        if (element.getAttribute(name) !== change.after) {
          if (name === 'style') unstyle(element, change);
        } else if (change.before === null) element.removeAttribute(name);
        else element.setAttribute(name, change.before);
      }
    }
    this.before.clear();
  }

  /** Whether the elements could not be measured, because the page does not show the scene. */
  get blind(): boolean {
    return this.unseen && this.seen();
  }

  private unseen = false;
  private seen = () => (this.view as SVGGElement).ownerSVGElement?.getClientRects?.().length !== 0;

  /** Find the elements of the tracks again, after the scene has drawn. */
  find(): void {
    const tracks = this.timeline.tracks ?? {};
    const found = new Map<string, Styled[]>();
    for (const element of this.view.querySelectorAll('[data-dc-id]')) {
      const id = element.getAttribute('data-dc-id')!;
      if (!Object.hasOwn(tracks, id)) continue;
      const copies = found.get(id);
      if (copies) copies.push(element as Styled);
      else found.set(id, [element as Styled]);
    }
    this.fixed = [...this.view.querySelectorAll(`[${FIXED}]`)] as Styled[];
    this.fixed = this.fixed.filter((element) => !inPage(element));
    const styled = [...this.view.querySelectorAll('[style*="transform"]')] as Styled[];
    this.unseen = !this.seen();
    const svg = styled.filter((element) => !inPage(element));
    const ownBox = (it: Styled) =>
      /^(fill|content)-box/.test(it.style.getPropertyValue('transform-box'));
    const boxed = svg.filter(ownBox);
    const boxes = boxed.length ? this.ruler.boxes(boxed) : [];
    const none = { x: 0, y: 0, width: 0, height: 0 };
    this.placed = new Map(svg.map((element) => [element, this.around(element)]));
    boxed.forEach((element, i) => this.placed.set(element, boxes[i] ?? none));
    this.parts = [];
    for (const [id, copies] of found) {
      const track = tracks[id]!;
      copies.forEach((element, copy) => {
        const html = inPage(element);
        this.parts.push({ element, track, copy, html, box: null, lines: [] });
      });
    }
    this.measure();
  }

  /** The ids of tracks that move nothing, because the scene draws no such element. */
  missing(): string[] {
    const there = new Set(this.parts.map((part) => part.element.getAttribute('data-dc-id')));
    return Object.keys(this.timeline.tracks ?? {}).filter((id) => !there.has(id));
  }

  /** Show the scene as it is at a time. */
  pose(time: number): void {
    this.release();
    if (this.ruler.plain) for (const element of this.placed.keys()) this.place(element);
    const lines = new Map<Styled, { length: number; draw: number }>();
    for (const part of this.parts) {
      const pose = poseAt(part.track, time, this.size.height, this.kit, part.copy);
      if (pose.hidden) {
        this.style(part.element, 'display', 'none');
        continue;
      }
      if (part.html) this.moveHtml(part.element, pose);
      else this.moveSvg(part, pose);
      for (const { shape, length } of part.lines) {
        const draw = (lines.get(shape)?.draw ?? 1) * pose.draw;
        lines.set(shape, { length, draw });
      }
    }
    // After every other change, since a track of the line itself may colour it.
    for (const [shape, { length, draw }] of lines) if (draw < 1) this.drawLine(shape, length, draw);
    this.moveCamera(time);
  }

  private measure(): void {
    if (this.ruler.plain) for (const element of this.placed.keys()) this.place(element);
    const turning = this.parts.filter((part) => !part.html && turns(part.track, this.kit));
    if (turning.length) {
      const boxes = this.ruler.boxes(turning.map((part) => part.element));
      turning.forEach((part, i) => (part.box = boxes[i] ?? null));
    }
    const drawn = this.parts.filter((part) => draws(part.track, this.kit));
    const shapes = drawn.map((part) => {
      const self = part.element.matches(SHAPES) ? [part.element] : [];
      return [...self, ...part.element.querySelectorAll(SHAPES)] as Styled[];
    });
    if (!shapes.some((some) => some.length)) return;
    const lengths = this.ruler.lengths(shapes.flat());
    let next = 0;
    drawn.forEach((part, i) => {
      part.lines = shapes[i]!.map((shape) => ({ shape, length: lengths[next++] ?? 0 }));
    });
  }

  private moveSvg({ element, box }: Part, pose: Posed): void {
    const [x, y] = [short(pose.x), short(pose.y)];
    const [scaleX, scaleY, rotate] = [fine(pose.scaleX), fine(pose.scaleY), short(pose.rotate)];
    const before = x || y ? `translate(${x} ${y})` : '';
    let after = '';
    if (scaleX !== 1 || scaleY !== 1 || rotate) {
      const at = box ?? { x: 0, y: 0, width: 0, height: 0 };
      const pivotX = short(at.x + pose.origin[0] * at.width);
      const pivotY = short(at.y + pose.origin[1] * at.height);
      const turn = rotate ? `rotate(${rotate}) ` : '';
      const size = scaleX !== 1 || scaleY !== 1 ? `scale(${scaleX} ${scaleY}) ` : '';
      after = `translate(${pivotX} ${pivotY}) ${turn}${size}translate(${short(-pivotX)} ${short(-pivotY)})`;
    }
    if (before || after) this.place(element, before, after);
    // Nothing to see, and a scale of 0 cannot be drawn.
    if (!scaleX || !scaleY) this.style(element, 'display', 'none');
    this.look(element, pose);
  }

  /** What a percentage is of, unless the element says so itself: the drawing it is in. */
  private around(element: Styled): Box {
    const inner = element.parentElement?.closest('svg');
    const numbers = (inner?.getAttribute('viewBox') ?? '').split(/[\s,]+/).map(Number);
    const side = (name: string, at: number) =>
      numbers[at] || parseFloat(inner?.getAttribute(name) ?? '') || 0;
    if (!inner || inner.contains(this.view)) return { x: 0, y: 0, ...this.size };
    return { x: 0, y: 0, width: side('width', 2), height: side('height', 3) };
  }

  /** Add to the transform of an SVG element, on the outside and on the inside of its own. */
  private place(element: Styled, before = '', after = ''): void {
    let box = this.placed.get(element);
    if (!box) {
      const own = element.getAttribute('transform') ?? '';
      const all = [before, own, after].filter(Boolean).join(' ');
      if (all !== own) this.attribute(element, 'transform', all);
      return;
    }
    const text = (name: string) => element.style.getPropertyValue(name);
    // Placed already, for a track and then for the camera: the point is the corner of the frame.
    if (text('transform-box') === 'view-box') box = this.around(element);
    const whole = [box.width, box.height] as const;
    const css = text('transform');
    const own = matrixOf(css || (element.getAttribute('transform') ?? ''), whole);
    const point = text('transform-origin') ? pointOf(text('transform-origin'), whole) : [0, 0];
    const [x, y] = [box.x + (point?.[0] ?? 0), box.y + (point?.[1] ?? 0)];
    const [outer, inner] = [matrixOf(before, whole)!, matrixOf(after, whole)!];
    if (own && point) {
      this.style(element, 'transform', written(chain(outer, around(own, [x, y]), inner)));
      this.style(element, 'transform-origin', '0 0');
      this.style(element, 'transform-box', 'view-box');
    } else if (before || after) {
      // Something only the browser can work out, such as `em` or `var()`. It keeps its own point.
      const [out, into] = [around(outer, [-x, -y]), around(inner, [-x, -y])];
      const middle = css || (own ? written(own) : '');
      this.style(element, 'transform', `${written(out)} ${middle} ${written(into)}`);
    }
  }

  /** Show the first part of a line, with the dashes and the units it has of its own. */
  private drawLine(shape: Styled, length: number, draw: number): void {
    const drawn = short(length * draw);
    for (const end of ['marker-start', 'marker-mid', 'marker-end']) {
      if (this.own(shape, end)) this.style(shape, end, 'none');
    }
    // A line of no length still shows its round ends.
    if (!drawn) return this.style(shape, 'stroke', 'none');
    const units = parseFloat(shape.getAttribute('pathLength') ?? '');
    const unit = units > 0 ? length / units : 1;
    if (units > 0) this.attribute(shape, 'pathLength', null);
    const dashes = dashesOf(this.own(shape, 'stroke-dasharray'), unit);
    const offset = parseFloat(this.own(shape, 'stroke-dashoffset')) * unit || 0;
    const part = drawnPart(drawn, length, dashes, offset);
    this.style(shape, 'stroke-dasharray', part.pattern.map(short).join(' '));
    if (offset || part.offset) this.style(shape, 'stroke-dashoffset', String(short(part.offset)));
  }

  /** What the scene says about a look that goes down to what is inside, or nothing. */
  private own(element: Styled, name: string): string {
    for (let at: Styled | null = element; at && at !== this.view; at = at.parentElement as Styled) {
      const found = at.style?.getPropertyValue(name) || at.getAttribute(name);
      if (found) return found;
    }
    return '';
  }

  private moveHtml(element: Styled, pose: Posed): void {
    const [x, y, rotate] = [short(pose.x), short(pose.y), short(pose.rotate)];
    const [scaleX, scaleY] = [fine(pose.scaleX), fine(pose.scaleY)];
    const own = element.style.getPropertyValue('transform');
    const turned = scaleX !== 1 || scaleY !== 1 || rotate;
    if (x || y || turned) {
      const around = (point: readonly string[], inside: string) =>
        `translate(${point.join(', ')}) ${inside} ` +
        `translate(${point.map((part) => `calc(-1 * ${part})`).join(', ')})`;
      const moves = [`translate(${x}px, ${y}px)`];
      // Its own transform keeps the point it turns around, and the track has another.
      if (own && own !== 'none') {
        const origin = originOf(element.style.getPropertyValue('transform-origin'));
        moves.push(
          around(
            origin.map((part) => (part === '0' ? '0px' : part)),
            own,
          ),
        );
      }
      if (turned) {
        const pivot = pose.origin.map((part) => `${short(part * 100)}%`);
        moves.push(around(pivot, `rotate(${rotate}deg) scale(${scaleX}, ${scaleY})`));
      }
      this.style(element, 'transform', moves.join(' '));
      this.style(element, 'transform-origin', '0 0');
    }
    if (pose.fill) this.style(element, 'color', pose.fill);
    this.look(element, pose);
  }

  private look(element: Styled, pose: Posed): void {
    if (pose.opacity < 1) {
      const own = element.style.getPropertyValue('opacity') || element.getAttribute('opacity');
      const share = own ? parseFloat(own) / (own.trim().endsWith('%') ? 100 : 1) : 1;
      const opacity = short(pose.opacity * share);
      this.style(element, 'opacity', String(opacity));
    }
    const blur = short(pose.blur);
    if (blur) {
      const own = element.style.getPropertyValue('filter') || element.getAttribute('filter');
      const others = own && own !== 'none' ? `${own} ` : '';
      this.style(element, 'filter', `${others}blur(${blur}px)`);
    }
    if (pose.fill) this.style(element, 'fill', pose.fill);
    if (pose.stroke) this.style(element, 'stroke', pose.stroke);
  }

  private moveCamera(time: number): void {
    const { width, height } = this.size;
    const view = viewAt(this.timeline.camera, time, this.size, this.kit);
    const [x, y, zoom, rotate] = [view.x, view.y, view.zoom, view.rotate].map(fine) as [
      number,
      number,
      number,
      number,
    ];
    const [middleX, middleY] = [short(width / 2), short(height / 2)];
    if (x === middleX && y === middleY && zoom === 1 && !rotate) return;
    const turn = rotate ? `rotate(${rotate}) ` : '';
    const [out, back] = [`translate(${middleX} ${middleY})`, `translate(${-middleX} ${-middleY})`];
    this.attribute(
      this.view as Styled,
      'transform',
      `${out} ${turn}scale(${zoom}) translate(${-x} ${-y})`,
    );
    // The camera undone, so that these stay where they are on the frame.
    const undo = rotate ? ` rotate(${-rotate})` : '';
    const still = `translate(${x} ${y}) scale(${1 / zoom})${undo} ${back}`;
    for (const element of this.fixed) {
      this.place(element, still);
    }
  }

  private attribute(element: Styled, name: string, value: string | null): void {
    this.change(element, name).after = value;
    if (value === null) element.removeAttribute(name);
    else element.setAttribute(name, value);
  }

  private style(element: Styled, name: string, value: string): void {
    const change = this.change(element, 'style');
    const written = element.getAttribute('style');
    // Later in the text wins, and the text is quicker to write than a style object.
    change.after = `${written ? `${written.replace(/;?\s*$/, ';')} ` : ''}${name}: ${value}`;
    change.names.add(name);
    element.setAttribute('style', change.after);
  }

  private change(element: Styled, name: string): Change {
    let changes = this.before.get(element);
    if (!changes) this.before.set(element, (changes = new Map<string, Change>()));
    let change = changes.get(name);
    if (!change) {
      const before = element.getAttribute(name);
      changes.set(name, (change = { before, after: before, names: new Set() }));
    }
    return change;
  }
}

/** What the stage did to an attribute. */
interface Change {
  before: string | null;
  after: string | null;
  /** The properties, when it is the style. */
  names: Set<string>;
}

/** Take the stage's part out of a style that the scene has written to in the meantime. */
function unstyle(element: Styled, { before, after, names }: Change): void {
  const [was, put] = [before, after].map((text) => {
    const copy = element.ownerDocument.createElement('i');
    copy.setAttribute('style', text ?? '');
    return copy.style;
  }) as [CSSStyleDeclaration, CSSStyleDeclaration];
  for (const name of names) {
    if (element.style.getPropertyValue(name) !== put.getPropertyValue(name)) continue;
    const own = was.getPropertyValue(name);
    if (own) element.style.setProperty(name, own);
    else element.style.removeProperty(name);
  }
}

/** Whether a track can ever leave a line of its element half drawn. */
function draws(track: Track, kit: KitMotion): boolean {
  if (track.draw) return true;
  const probe = (at: number) => poseAt(track, at, 1, kit).draw < 1;
  const { enter, exit } = track;
  return Boolean((enter && probe(enter.at)) || (exit && probe(exit.at + exit.dur)));
}
