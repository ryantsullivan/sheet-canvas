// The page of every file in the project, of all kinds, at /k/home/ of the engine that has the project's
// address. `pnpm home:page` builds it into the engine, so no canvas has to.
import { THE_AI } from '../src/ai';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import './home.css';
import { TooltipProvider } from '../src/components/Button';
import { goTo, type Ask } from '../src/patterns/AskClaude';
import { FilesHome } from '../src/patterns/FilesHome';
import { brought, justMade } from '../src/patterns/brought';
import { begun } from '../src/patterns/FirstVersion';
import { FIRST_VERSION, Halfway, type Given, type NamedFile } from '../src/patterns/given';
import { Away, called, type HomeFile } from '../src/patterns/homeFiles';
import { KIND_ICONS, projectFiles } from '../src/patterns/finder';
import { awaits, deletedOf, filesOf, kindsOf, type Listing } from '../src/patterns/listed';
import { keepTheme } from '../src/theme';
import type { FilePart, PartLook, Placing, Usage } from '../src/patterns/links';

/** How often the files are looked at again, and how soon where some are still being read. */
const AGAIN = 5000;
const SOON = 1000;
const AWAY =
  'The canvas is not answering, so this list may be out of date. Your files are safe. The list comes back when Claude Code runs in this project.';

/** A proxy in front of the engine answers these when the engine does not. */
const isAway = ({ status }: Response) => [502, 503, 504].includes(status);

/** Something that it needs was there and is not any more. */
class Gone extends Error {
  /** The files that are not there, where a request named some. */
  paths: string[] = [];
}

/** Why the engine did not do it, in its own words where it has some for people. */
async function refusal(response: Response, instead: string): Promise<Error> {
  if (response.status === 410) {
    const said = await response.text();
    const isPlain = response.headers.get('content-type')?.startsWith('text/plain');
    const { why, gone } = isPlain
      ? { why: said, gone: [] }
      : (JSON.parse(said) as { why: string; gone: string[] });
    return Object.assign(new Gone(why), { paths: gone });
  }
  const plain = response.headers.get('content-type')?.startsWith('text/plain');
  const why = plain && (await response.text()).trim();
  return why ? new Error(why) : new (isAway(response) ? Away : Error)(instead);
}

/** Ask the engine for something. It fails with why, or with `failed` where there is no answer. */
async function post<T>(where: string, body: object, failed: string): Promise<T> {
  let response: Response;
  const json = !(body instanceof Blob);
  try {
    response = await fetch(`/api/${where}`, {
      method: 'POST',
      ...(json && { headers: { 'content-type': 'application/json' } }),
      body: json ? JSON.stringify(body) : body,
    });
  } catch {
    throw new Away(`${failed}: the canvas has stopped. Ask ${THE_AI} to open it again.`);
  }
  if (!response.ok) throw await refusal(response, `${failed}. Try again in a moment.`);
  return (await response.json()) as T;
}

/** Read something from the engine. It fails with why, or with `failed` where there is no answer. */
async function get<T>(where: string, asked: Record<string, string>, failed: string): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`/api/${where}?${new URLSearchParams(asked)}`, { cache: 'no-store' });
  } catch {
    throw new Away(`${failed}: the canvas has stopped. Ask ${THE_AI} to open it again.`);
  }
  if (!response.ok) throw await refusal(response, `${failed}. Try again in a moment.`);
  return (await response.json()) as T;
}

/** Its parts and pictures are the ones that any canvas gets of a file of another. */
const placing: Placing = {
  parts: async ({ kind, path }) => {
    const failed = 'What can be shown of it could not be read';
    const asked = { kind: kind!, src: path };
    return (await get<{ views: FilePart[] }>('embed/views', asked, failed)).views;
  },
  look: async ({ kind, path }, view): Promise<PartLook> => {
    const asked = { kind: kind!, src: path, w: '960', h: '540', ...(view ? { view } : {}) };
    const drawn = await get<{ svg: string; problem?: string }>('embed', asked, 'It was not drawn');
    if (drawn.problem) return { problem: `${drawn.problem.replace(/\.$/, '')}.` };
    return { picture: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(drawn.svg)}` };
  },
  place: async ({ kind, path }, view, into) => {
    const body = { path: into.path, block: { kind, src: path, ...(view ? { view } : {}) } };
    const { href } = await post<{ href: string }>(
      of(into.kind, 'place'),
      body,
      `It was not placed in ${called(into)}`,
    );
    goTo(href);
  },
};

const NONE: Ask[] = [];
const of = (kind: string | undefined, act: string) => `${encodeURIComponent(kind!)}/home/${act}`;

function useListing() {
  const [listing, setListing] = useState<Listing | null>(null);
  const [now, setNow] = useState(Date.now);
  const [problem, setProblem] = useState<string | null>(null);
  /** How many times it was asked for. An answer that a later one overtook is out of date. */
  const asked = useRef(0);
  const tag = useRef<string | null>(null);
  const unfinished = useRef(false);
  /** Has them read again soon, whatever the next time was to be. */
  const hurry = useRef(() => {});
  /** Reads them again, and answers whether the engine is there. */
  const read = useCallback(async () => {
    const mine = ++asked.current;
    let why = AWAY;
    let there = false;
    try {
      const response = await fetch('/api/home/files', {
        cache: 'no-store',
        headers: tag.current ? { 'if-none-match': tag.current } : {},
      });
      there = !isAway(response);
      if (response.status !== 304) {
        if (!response.ok) {
          why = (await refusal(response, AWAY)).message;
          throw new Error(why);
        }
        const next = (await response.json()) as Listing;
        if (mine !== asked.current) return there;
        tag.current = response.headers.get('etag');
        unfinished.current = !!next.unfinished || awaits(next);
        setListing(next);
        // It was read for something that was done just now, such as a question for Claude.
        if (unfinished.current) hurry.current();
      }
      if (mine !== asked.current) return there;
      setProblem(null);
    } catch {
      if (mine !== asked.current) return there;
      setProblem(why);
    }
    setNow(Date.now());
    return there;
  }, []);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let closed = false;
    const again = async () => {
      clearTimeout(timer);
      const start = performance.now();
      if (document.visibilityState === 'visible') await read();
      clearTimeout(timer);
      // Where looking through the project is slow, it is done less often.
      const slow = Math.min(12 * AGAIN, 10 * (performance.now() - start));
      const rest = unfinished.current ? SOON : Math.max(AGAIN, slow);
      if (!closed) timer = setTimeout(() => void again(), rest);
    };
    hurry.current = () => {
      clearTimeout(timer);
      if (!closed) timer = setTimeout(() => void again(), SOON);
    };
    const seen = () => {
      if (document.visibilityState === 'visible') void again();
    };
    // The browser can bring this page back as it was left.
    const back = (e: PageTransitionEvent) => e.persisted && void again();
    void again();
    document.addEventListener('visibilitychange', seen);
    addEventListener('pageshow', back);
    return () => {
      closed = true;
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', seen);
      removeEventListener('pageshow', back);
    };
  }, [read]);
  return { listing, now, problem, read };
}

/** Where a copy is, and the folder for the next one. */
interface Copy {
  path: string;
  folder: string;
}

/** A new file whose request for Claude is not sent yet, with what was stored for it. */
interface Started {
  title: string;
  kind: string;
  path: string;
  href: string;
  /** The folders of the copies that stay in the project (`true`) and of those that do not. */
  folders: Map<boolean, string>;
  /** The paths of the copies, by the file and where they are. */
  stored: Map<string, string>;
  /** It was in the list since. When it is not there any more, somebody deleted it. */
  listed?: boolean;
}

/** Makes a file, stores what Claude is to work from, asks for a first version and opens it, in that order. */
function useStart(listing: Listing | null, read: () => Promise<boolean>) {
  const started = useRef<Started | null>(null);
  const isListed = ({ kind, path }: Started) =>
    !!listing?.files.some((f) => f.kind === kind && f.path === path);
  if (started.current && isListed(started.current)) started.current.listed = true;
  return async (
    title: string,
    kind: string,
    { files, text, keep }: Given,
    one: string,
    say: (doing: string) => void,
  ) => {
    let it = started.current;
    if (it?.title !== title || it.kind !== kind || (it.listed && !isListed(it))) {
      say(`Making the ${one}…`);
      const failed = `No ${one} was made`;
      const made = await post<{ path: string; href: string }>(of(kind, 'begin'), { title }, failed);
      it = started.current = { title, kind, ...made, folders: new Map(), stored: new Map() };
    }
    const { path, href, folders, stored } = it;
    try {
      // It was made, and then everything was taken out.
      if (!files.length) {
        started.current = null;
        return goTo(href);
      }
      const paths: string[] = [];
      for (const file of files) {
        const key = `${keep} ${file.id}`;
        let at = file.path ?? stored.get(key);
        if (!at) {
          const its = called({ title: file.name, path: '' });
          say(`Storing ${its}…`);
          const folder = folders.get(keep);
          const store = (place: { folder: string } | { of: string }) => {
            const query = new URLSearchParams({ name: file.name, ...place, keep: String(keep) });
            const failed = `${its} was not stored`;
            return post<Copy>(`home/context?${query}`, file.bytes!, failed);
          };
          const copy = await store(folder ? { folder } : { of: path }).catch((why: unknown) => {
            // Its folder is gone, so it gets another.
            if (folder && why instanceof Gone) return store({ of: path });
            throw why;
          });
          folders.set(keep, copy.folder);
          stored.set(key, (at = copy.path));
        }
        paths.push(at);
      }
      say(`Asking ${THE_AI}…`);
      const { id } = await post<{ id: string }>(
        'home/ask',
        {
          text: text.trim() || FIRST_VERSION,
          file: { kind, path, title },
          begins: true,
          files: paths,
        },
        'The request was not sent',
      );
      begun.keep({ id, kind, path });
    } catch (why) {
      // A copy that is gone is stored again next time, and the others are not.
      if (why instanceof Gone)
        for (const [key, at] of stored) if (why.paths.includes(at)) stored.delete(key);
      await read();
      const its = why instanceof Error ? why.message : String(why);
      throw new Halfway(
        `${called({ title, path })} was made, but ${THE_AI} was not asked. ${its} Try again to go on with the same ${one}.`,
        href,
      );
    }
    started.current = null;
    goTo(href);
  };
}

function Home() {
  const { listing, now, problem, read } = useListing();
  const start = useStart(listing, read);
  const kinds = useMemo(() => (listing ? kindsOf(listing, KIND_ICONS) : []), [listing]);
  const files = useMemo(() => listing && filesOf(listing, now), [listing, now]);
  const deleted = useMemo(() => listing && deletedOf(listing, now), [listing, now]);
  const word = ({ kind }: { kind?: string }) => kinds.find((k) => k.id === kind)?.one ?? 'file';
  /** Do something to a file, and look at them all again. */
  const change = async <T,>(where: string, body: object, failed: string): Promise<T> => {
    try {
      return await post<T>(where, body, failed);
    } finally {
      await read();
    }
  };
  const restore = async (id: string, file: { title: string; path: string }) => {
    const failed = `${called(file)} did not come back`;
    return (await change<{ path: string }>('home/restore', { id }, failed)).path;
  };
  return (
    <FilesHome
      words={{ one: 'file', many: 'files' }}
      title="All files"
      kinds={kinds}
      files={files}
      problem={problem}
      onReach={read}
      onFind={projectFiles.inside}
      onNew={async (title, kind) => {
        const failed = `No ${word({ kind })} was made`;
        const made = await post<{ path: string; href: string }>(
          of(kind, 'begin'),
          { title },
          failed,
        );
        justMade.keep(kind!, made.path);
        goTo(made.href);
      }}
      onBring={async (file, kind) => {
        const where = `${of(kind, 'bring')}?${new URLSearchParams({ name: file.name })}`;
        const made = await post<{ path: string; href: string; notes?: string[] }>(
          where,
          file,
          `${called({ title: file.name, path: '' })} was not opened`,
        );
        brought.keep(kind, made.path, made.notes);
        goTo(made.href);
      }}
      onRename={async (file, title) => {
        const { kind, path } = file;
        await change(of(kind, 'rename'), { path, title }, `${called(file)} was not renamed`);
      }}
      onCopy={async (file: HomeFile) => {
        const { kind, path } = file;
        const failed = `${called(file)} was not copied`;
        return (await change<{ path: string }>(of(kind, 'copy'), { path }, failed)).path;
      }}
      onDelete={async (file) => {
        const { kind, path } = file;
        const failed = `${called(file)} was not deleted`;
        const { id } = await change<{ id: string }>(of(kind, 'delete'), { path }, failed);
        return { id, back: () => restore(id, file) };
      }}
      deleted={deleted ?? []}
      onPutBack={(file) => restore(file.id, file)}
      onUsed={({ kind, path }) =>
        get<Usage>('home/used', { kind: kind!, path }, 'Where it is used could not be read')
      }
      placing={placing}
      fromFiles={{
        onStart: (title, kind, given, say) => start(title, kind, given, word({ kind }), say),
        onNamed: (q) =>
          get<{ files: NamedFile[]; cut: boolean }>('home/named', { q }, 'It was not looked for'),
      }}
      asking={{
        asks: listing?.asks ?? NONE,
        onAsk: async (text, file, from) => {
          const asked = { text, file, ...from };
          const { id } = await change<{ id: string }>('home/ask', asked, 'It was not sent');
          if (from?.begins && file?.kind) begun.keep({ id, kind: file.kind, path: file.path });
        },
        onAgain: ({ id }) => change('home/ask/again', { id }, 'It was not sent'),
        onForget: ({ id }) => change('home/ask/drop', { id }, 'It was not closed'),
        onTakeBack: async ({ id }) => {
          const only = { id, unlessGiven: true };
          const failed = 'It was not taken back';
          return (await change<{ given: boolean | null }>('home/ask/drop', only, failed)).given;
        },
      }}
    />
  );
}

keepTheme();
createRoot(document.getElementById('root')!).render(
  <TooltipProvider>
    <Home />
  </TooltipProvider>,
);
