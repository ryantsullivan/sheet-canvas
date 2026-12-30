import { useEffect, useRef, useState } from 'react';
import clsx from 'clsx';
import { Button } from '../components/Button';
import { ImageOff } from '../icons';
import { EmbeddedVideo, type EmbedVideo } from './EmbeddedVideo';

/** A part of another file, as a host stores it. `src` is its path in the project. */
export interface LiveBlockRef {
  kind: string;
  src: string;
  view?: string;
}

/** What `GET /api/embed` answers. */
interface Drawn {
  svg: string;
  title: string;
  live: string[];
  video?: EmbedVideo;
  problem?: string;
  href?: string;
}

/** How long after a change to draw again, so a run of them is drawn once. */
const QUIET_MS = 250;
/** How long to wait before listening again to a document whose connection dropped. */
const RETRY_MS = 4000;
/** How often to ask again for a block that could not be shown. */
const AGAIN_MS = 5000;

/** Hears each change of a live document, without keeping a copy of it. */
function listen(key: string, changed: () => void): () => void {
  let socket: WebSocket;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  let dropped = false;
  const open = () => {
    const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
    socket = new WebSocket(
      `${scheme}://${location.host}/ws?watch=1&doc=${encodeURIComponent(key)}`,
    );
    socket.binaryType = 'arraybuffer';
    // It may have changed while nobody listened.
    socket.onopen = () => {
      if (dropped) changed();
    };
    socket.onmessage = ({ data }: MessageEvent<ArrayBuffer>) => {
      const [type, step] = new Uint8Array(data);
      // A sync message (0) that carries an update (2), in the y-websocket protocol.
      if (type === 0 && step === 2) changed();
    };
    socket.onclose = () => {
      if (stopped) return;
      dropped = true;
      retry = setTimeout(open, RETRY_MS);
      // The file can be gone.
      changed();
    };
  };
  open();
  return () => {
    stopped = true;
    clearTimeout(retry);
    socket.close();
  };
}

const RUNS = new Set(['script', 'foreignobject', 'iframe', 'object', 'embed', 'audio', 'video']);
const PICTURE = /^data:image\/(png|jpeg|gif|webp|avif);/i;
/** In an image element the browser runs and fetches nothing that is in the picture. */
const DRAWING = /^data:image\/svg\+xml[;,]/i;
const HOLDS_IMAGE = new Set(['image', 'feimage']);
/** Something fetched, other than a part of the drawing or a picture inside it. */
const FETCHES = /@import|image-set\(|\bsrc\(|url\(\s*(?!['"]?(#|data:(image|font)\/))/i;

/** The text of a style with `\72` and `\r` as the letters that they stand for. */
const unescaped = (css: string) =>
  css.replace(/\\(?:([\da-f]{1,6})\s?|([^]))/gi, (_, code?: string, letter?: string) =>
    code ? String.fromCodePoint(Math.min(parseInt(code, 16), 0x10ffff)) : letter!,
  );
const fetches = (css: string) => FETCHES.test(unescaped(css));

/** The fonts that drawings brought, each once. */
const brought = new Set<string>();
const families = new Set<string>();
const familyOf = (rule: string) =>
  /font-family\s*:\s*(['"]?)([^;'"}]+)\1/i.exec(rule)?.[2]!.trim().toLowerCase();

/** A browser reads `@font-face` only outside of a shadow tree. A font that the page has itself stays. */
function bringFonts(drawing: SVGSVGElement) {
  const rules = [...drawing.querySelectorAll('style')].flatMap(
    (style) => style.textContent.match(/@font-face\s*\{[^}]*\}/gi) ?? [],
  );
  const own = new Set(
    [...document.fonts].map((font) => font.family.replace(/['"]/g, '').toLowerCase()),
  );
  const fresh = rules.filter((rule) => {
    const family = familyOf(rule);
    return family && !brought.has(rule) && (!own.has(family) || families.has(family));
  });
  if (!fresh.length) return;
  const sheet = new CSSStyleSheet();
  for (const rule of fresh) {
    brought.add(rule);
    families.add(familyOf(rule)!);
    sheet.insertRule(rule, sheet.cssRules.length);
  }
  document.adoptedStyleSheets.push(sheet);
}

/**
 * The drawing of a block, safe to put in the page. Its owner draws without scripts and without anything
 * fetched. This leaves out what is not so, in case it did not.
 */
export function safeDrawing(svg: string): SVGSVGElement | null {
  const parsed = new DOMParser().parseFromString(svg, 'image/svg+xml');
  const root = parsed.documentElement;
  if (root.localName !== 'svg' || parsed.getElementsByTagName('parsererror').length) return null;
  for (const at of [root, ...root.querySelectorAll('*')]) {
    const name = at.localName.toLowerCase();
    const animates = /^(animate|set)/.test(name);
    if (RUNS.has(name) || animates || (name === 'style' && fetches(at.textContent))) {
      at.remove();
      continue;
    }
    const isPicture = (address: string) =>
      PICTURE.test(address) || (HOLDS_IMAGE.has(name) && DRAWING.test(address));
    for (const { name, localName, value } of [...at.attributes]) {
      const leads = localName.toLowerCase() === 'href' && !/^\s*#/.test(value);
      const runs = localName.toLowerCase().startsWith('on');
      if (runs || (leads && !isPicture(value.trim())) || (!leads && fetches(value))) {
        at.removeAttribute(name);
      }
    }
  }
  return document.importNode(root, true) as unknown as SVGSVGElement;
}

/** The drawing in a tree of its own, so that two blocks never share ids or styles. */
function Drawing({ svg, title }: { svg: string; title: string }) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const at = host.current!;
    const root = at.shadowRoot ?? at.attachShadow({ mode: 'open' });
    const drawing = safeDrawing(svg);
    if (drawing) bringFonts(drawing);
    root.replaceChildren(...(drawing ? [drawing] : []));
    drawing?.setAttribute('aria-hidden', 'true');
    // The browser would show it as a tip over the whole drawing.
    drawing?.querySelector(':scope > title')?.remove();
    drawing?.setAttribute('style', 'display:block;width:100%;height:100%');
  }, [svg]);
  return <div ref={host} className="dc-block-drawing" role="img" aria-label={title} />;
}

/**
 * A live part of another file in a page: a slide, a range or a chart, an artboard, a section or a clip. It
 * fills the width that it is given, is drawn again when its file changes, and leads to the file.
 */
export function LiveBlock({
  block: { kind, src, view },
  height,
  title: given,
  what,
  onUpdate,
  className,
}: {
  block: LiveBlockRef;
  /** In CSS pixels. A clip has the height of its own shape. */
  height: number;
  /** What the host calls it, in place of its own title. */
  title?: string;
  /** What its file is called in a sentence: "deck". */
  what: string;
  /** Stores the view of the newer version of a clip. */
  onUpdate?: (view: string) => void;
  className?: string;
}) {
  const frame = useRef<HTMLElement>(null);
  const [width, setWidth] = useState(0);
  const which = JSON.stringify([kind, src, view ?? null]);
  const [got, setGot] = useState<{ which: string; drawn: Drawn | null } | null>(null);
  const [turn, setTurn] = useState(0);
  const asks = useRef(false);

  useEffect(() => {
    // A drag of the window's edge asks for one size at its end.
    let timer: ReturnType<typeof setTimeout> | undefined;
    const sizes = new ResizeObserver(([entry]) => {
      const now = Math.round(entry!.contentRect.width);
      clearTimeout(timer);
      timer = setTimeout(() => setWidth((had) => now || had), QUIET_MS);
    });
    setWidth(Math.round(frame.current!.clientWidth));
    sizes.observe(frame.current!);
    return () => {
      clearTimeout(timer);
      sizes.disconnect();
    };
  }, []);

  useEffect(() => {
    if (!width) return;
    const stop = new AbortController();
    asks.current = true;
    const asked = new URLSearchParams({ kind, src, w: `${width}`, h: `${height}` });
    if (view) asked.set('view', view);
    const read = async () => {
      const response = await fetch(`/api/embed?${asked}`, {
        cache: 'no-store',
        signal: stop.signal,
      });
      if (!response.ok) throw new Error(`${response.status}`);
      setGot({ which, drawn: (await response.json()) as Drawn });
    };
    read()
      .catch(() => {
        // What was drawn stays while the engine is away.
        if (!stop.signal.aborted) {
          setGot((had) => (had?.which === which && had.drawn ? had : { which, drawn: null }));
        }
      })
      .finally(() => {
        if (!stop.signal.aborted) asks.current = false;
      });
    return () => stop.abort();
  }, [kind, src, view, which, width, height, turn]);

  const now = got?.which === which ? got : null;
  const drawn = now?.drawn;
  const live = JSON.stringify(drawn?.live ?? []);
  const broken = !!now && (!drawn || !!drawn.problem);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const changed = () => {
      clearTimeout(timer);
      timer = setTimeout(() => setTurn((n) => n + 1), QUIET_MS);
    };
    const stops = (JSON.parse(live) as string[]).map((key) => listen(key, changed));
    return () => {
      clearTimeout(timer);
      stops.forEach((stop) => stop());
    };
  }, [live]);
  // A missing file or canvas can be there by now, which no document tells.
  useEffect(() => {
    if (!broken) return;
    // One that is slow to draw gets its time.
    const again = () =>
      !asks.current && document.visibilityState === 'visible' && setTurn((n) => n + 1);
    const timer = setInterval(again, AGAIN_MS);
    return () => clearInterval(timer);
  }, [broken]);

  const title = given || drawn?.title || src;
  const problem = drawn ? drawn.problem : 'It could not be drawn. The canvas may have stopped';
  return (
    <figure ref={frame} className={clsx('dc-block', className)} contentEditable={false}>
      {broken ? (
        <div className="dc-block-gone" role="status">
          <ImageOff size={16} aria-hidden="true" />
          <p>
            <b>{given || src}</b> {problem?.replace(/\.$/, '')}.
          </p>
          <Button size="sm" onClick={() => setTurn((n) => n + 1)}>
            Try again
          </Button>
        </div>
      ) : drawn?.video ? (
        <EmbeddedVideo title={title} video={drawn.video} onUpdate={onUpdate} transcript />
      ) : (
        <div style={{ height }} aria-busy={!drawn}>
          {drawn && <Drawing svg={drawn.svg} title={title} />}
        </div>
      )}
      {!broken && (
        <figcaption className="dc-block-about">
          <span>{title}</span>
          {drawn?.href && (
            <a href={drawn.href} aria-label={`Open the ${what} ${src}`}>
              Open the {what}
            </a>
          )}
        </figcaption>
      )}
    </figure>
  );
}
