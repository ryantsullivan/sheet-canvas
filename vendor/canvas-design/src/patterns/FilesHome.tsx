import { AI, AI_COMMANDS, THE_AI, THE_AI_FIRST } from '../ai';
import {
  useDeferredValue,
  useEffect,
  useLayoutEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
  type FocusEvent,
  type FormEvent,
  type MouseEvent,
} from 'react';
import { offer, useCommandKeys, type Command } from '../commands';
import { Button, IconButton } from '../components/Button';
import { PageMenu } from '../components/PageMenu';
import { FileInput, Plus, Redo2, Sparkles, Undo2, X } from '../icons';
import {
  AskClaudeButton,
  Asks,
  inWords,
  useAskDraft,
  type Ask,
  type AskedFile,
  type Asking,
  type Draft,
  goTo,
} from './AskClaude';
import { CommandMenu } from './CommandMenu';
import { FileCard, FileHead, FileRow, commandsOf, type CardActs, type PageAct } from './FileCard';
import {
  fitOf,
  openedLast,
  useInside,
  versionOf,
  type FileFinder,
  type FindInside,
} from './finder';
import { FoundInside } from './FoundInside';
import { DELETED, DeletedRow, HomeLines, WAITING, WaitingRow, type HomeLine } from './HomeLines';
import {
  Away,
  called,
  capital,
  keyOf,
  takerOf,
  waitingWords,
  type Back,
  type DeletedFile,
  type FileKind,
  type HomeFile,
} from './homeFiles';
import { HomeSearch } from './HomeSearch';
import { saysUnknown, saysUnread, type Placing, type Usage } from './links';
import { useDropped } from './dropped';
import {
  Halfway,
  MOST,
  NOTHING_GIVEN,
  TOO_MANY,
  checkThere,
  givenByName,
  noteOn,
  sift,
  type Given,
  type GivingFiles,
  type NamedFile,
} from './given';
import { ChooseButton, NewFileButton, NewFileForm, UNTITLED } from './NewFile';
import { PlaceInDialog } from './PlaceIn';
import { ShortcutSheet } from './ShortcutSheet';
import { useSteps } from './steps';
import { DeleteUsedDialog, UsedInDialog } from './UsedIn';
import { Undoing, type Removed, type Step, type Tracked } from './undoing';

export interface FilesHomeProps {
  /** The word for a file: `{ one: 'deck', many: 'decks' }`, or that for any file where there are kinds. */
  words: { one: string; many: string };
  /** What the page is called. Left out, it is the word for many files. */
  title?: string;
  /**
   * The kinds of files, in the order to show them. The page can then show one kind at a time, which is in
   * its address as `?kind=`, and a new file is of one that can be made. Keep the list the same between
   * renders where nothing in it changed.
   */
  kinds?: FileKind[];
  /** The last changed first, or null until they are known. */
  files: HomeFile[] | null;
  /** Why they could not be listed. */
  problem?: string | null;
  /**
   * Whether files can be opened after all, asked at a press on one while there is a `problem`. Where they
   * cannot, the problem is said again and the page stays. Left out, the file is opened.
   */
  onReach?: () => Promise<boolean>;
  /** Make a file and open it. Like the others it fails with a sentence for the person. */
  onNew: (title: string, kind: string) => Promise<void>;
  /** Make a file of one of another program, for the kinds that say in `brings` which they take, and open it. */
  onBring?: (file: File, kind: string) => Promise<void>;
  /** Give a file another title. It is done once `files` has it. */
  onRename?: (file: HomeFile, title: string) => Promise<void>;
  /** Make a copy beside it, and answer with the path of that. */
  onCopy?: (file: HomeFile) => Promise<string>;
  /** The paths of the files that have these words in their content, the best first. */
  onSearch?: (words: string) => Promise<string[]>;
  /**
   * Delete a file, and answer with what brings it back, which can answer with the path it has then. Where
   * there is a list of the deleted ones, give its `id` there too, so that both know what the other did.
   */
  onDelete?: (file: HomeFile) => Promise<Back | { id: string; back: Back }>;
  /** Look for words inside the files too, of one kind or, where that is empty, of all. */
  onFind?: FindInside;
  /** The files that were deleted before, the last first. */
  deleted?: DeletedFile[];
  /** Put one of them back, and answer with the path it has then. */
  onPutBack?: (file: DeletedFile) => Promise<string>;
  /**
   * Which files use this one, read anew each time. It is asked for by the person, and before a file is
   * deleted: when others use it, the person is asked first.
   */
  onUsed?: (file: HomeFile) => Promise<Usage>;
  /** Places a live block of a file in another, for files that can (`place` in `can`) and kinds that hold them. */
  placing?: Placing;
  /** Starting a new file from files that Claude works from. */
  fromFiles?: GivingFiles;
  /** Asking Claude from the page. Left out, what to say to it about a file is copied instead. */
  asking?: Asking;
}

/** How long after the last letter the content of the files is searched. */
const PAUSE = 150;

/** The files whose content has the words that are searched for. */
function useFound(words: string, onSearch?: (words: string) => Promise<string[]>): string[] {
  const [found, setFound] = useState<string[]>([]);
  const search = useRef(onSearch);
  search.current = onSearch;
  useEffect(() => {
    if (!words || !search.current) return setFound([]);
    let late = false;
    // What was found for the words before stays until then.
    const timer = setTimeout(() => {
      search.current!(words).then(
        (paths) => late || setFound(paths),
        // The titles are searched all the same.
        () => late || setFound([]),
      );
    }, PAUSE);
    return () => {
      late = true;
      clearTimeout(timer);
    };
  }, [words]);
  return found;
}

/** How long the note stays after Undo, so that a second press does not land on what is behind it. */
const LINGER = 600;

/** Below this many, all of them can be seen at once. */
const MANY = 9;

/** How many of the files opened last are under the search. */
const RECENT = 6;

/** A deletion that takes longer is said while it goes on. */
const SLOW = 300;
/** Why a file was not deleted when the person chose to keep it, which is no failure. */
const KEPT = new Error('It was kept.');

const ANY = '';
/** What a search found: the files, and the places inside them. */
const FOUND = '.dc-home-files .dc-file-open, .dc-found li li a';
const NONE: DeletedFile[] = [];
const NO_KINDS: FileKind[] = [];

/** The kind that the page's address asks for, which a press on another changes. Back works. */
function useKindInAddress(): [string, (kind: string) => void] {
  const read = () => new URLSearchParams(location.search).get('kind') ?? ANY;
  const [kind, setKind] = useState(read);
  useEffect(() => {
    const back = () => setKind(read());
    addEventListener('popstate', back);
    return () => removeEventListener('popstate', back);
  }, []);
  const choose = (next: string) => {
    if (next === read()) return;
    const to = new URL(location.href);
    if (next) to.searchParams.set('kind', next);
    else to.searchParams.delete('kind');
    history.pushState(null, '', to);
    setKind(next);
  };
  return [kind, choose];
}

/** "designs or boards". */
const eitherOf = (words: string[]) =>
  new Intl.ListFormat('en', { type: 'disjunction' }).format(words);

/**
 * The line that is open or, as null, that none is. `auto` is one that opened by itself, as nothing else was
 * there to see. That one closes with another choice of what to show, and one the person opened does not.
 */
type Line = { name: string | null; auto?: boolean };

/** What the page looked like as the person left it for a file, to find it so when they come back. */
interface Left {
  query: string;
  count: number;
  line?: Line;
  /** How many files of that line were drawn. */
  rows: number;
  /**
   * The first of them that was seen, and how far it was above the top of its list. The rows that were not
   * drawn yet have no height of their own, so how far the list was scrolled does not say where it was.
   */
  row: number;
  above: number;
  y: number;
  /** What had the keys: the search, or the link that leads there. */
  on?: 'search' | { href: string };
}
const LEFT = 'dc-home';
const forget = () => history.replaceState({ ...history.state, [LEFT]: undefined }, '');
const wasLeft = (): Left | undefined => (history.state as { [LEFT]?: Left } | null)?.[LEFT];

/** Whether an empty field has the keys, which is not the title of a card that is being changed. */
const emptied = (at: Element) =>
  at instanceof HTMLInputElement && !at.value && !at.classList.contains('dc-file-title');

/** The path of a card, however it was given: one that `onCopy` made has the kind of what it is a copy of. */
const at = (kind: string | undefined, path: string) => keyOf({ kind, path });

/**
 * The page of every file in the project, of one kind or of all: a new one from its title, and for each its
 * picture and a menu to rename, duplicate and delete it, with undo. With many it can be searched. Read
 * the list again now and then, and after each change.
 */
export function FilesHome({
  words,
  title: heading = capital(words.many),
  kinds: known,
  files,
  problem,
  onReach,
  onNew,
  onBring,
  onRename,
  onCopy,
  onSearch,
  onDelete,
  onFind,
  deleted = NONE,
  onPutBack,
  onUsed,
  placing,
  fromFiles,
  asking,
}: FilesHomeProps) {
  const [left] = useState(wasLeft);
  const [query, setQuery] = useState(left?.query ?? '');
  const [asked, setAsked] = useKindInAddress();
  const [line, setLine] = useState<Line | undefined>(left?.line);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  /** Whether a file could not be opened because of the `problem`. */
  const [blocked, setBlocked] = useState(false);
  /** Why no new file was made, which its form says while it is there. */
  const [refused, setRefused] = useState<string | null>(null);
  /** Whether what was said to have failed did so because the canvas had stopped. */
  const stopped = useRef(false);
  const [said, setSaid] = useState<string | null>(null);
  /** Whether a new file was asked for without a title. */
  const [untitled, setUntitled] = useState(false);
  const [naming, setNaming] = useState<string | null>(null);
  /** Whether to say that a file was deleted. Undo works on after the note is closed. */
  const [noted, setNoted] = useState(false);
  /** The deletion that was undone just now. */
  const [over, setOver] = useState<Step | null>(null);
  /** Whether the form for a new file is open, and the kind that was chosen in it. */
  const [starting, setStarting] = useState(false);
  /** The file whose uses are shown, with them once they are known or why they are not. */
  const [using, setUsing] = useState<{
    file: HomeFile;
    usage: Usage | null;
    problem: string | null;
  } | null>(null);
  /** The file of which a part is being placed. */
  const [giving, setGiving] = useState<HomeFile | null>(null);
  /** A file that others use, until the person has said whether it goes. */
  const [questions, setQuestions] = useState<
    { file: HomeFile; usage: Usage; answer: (deletes: boolean) => void }[]
  >([]);
  /** What is not known about the files that used the last deleted one. */
  const [unsure, setUnsure] = useState<{ key: string; text: string } | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  /** The title that is typed for it, wherever its field is. */
  const [title, setTitle] = useState('');
  const type = (title: string) => {
    setTitle(title);
    setRefused(null);
    setUntitled(false);
  };
  /** What was said about a missing title goes when the person goes on elsewhere, but not to another window. */
  const leaveTitle = (e: FocusEvent<HTMLInputElement>) => {
    const { target, relatedTarget } = e;
    if (document.activeElement !== target && !target.form?.contains(relatedTarget))
      setUntitled(false);
  };
  /** What Claude is to work from in the new file, which stays until that has begun. */
  const [given, setGiven] = useState(NOTHING_GIVEN);
  /** Why some files were not added to that. */
  const [ungiven, setUngiven] = useState<string | null>(null);
  /** What is being done for the new file, and the one that was made although Claude was not asked. */
  const [doing, setDoing] = useState<string | null>(null);
  const [made, setMade] = useState<{ title: string; kind: string; href: string } | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const page = useRef<HTMLElement>(null);
  /** What is typed for Claude, about which file, and why it was not sent. */
  const [draft, keepDraft] = useAskDraft(!!asking);
  const drafted = useRef(draft);
  const setDraft = (next: Draft) => keepDraft((drafted.current = next));
  /** The request that is on its way. */
  const onItsWay = useRef<Promise<unknown> | null>(null);
  const [writing, setWriting] = useState(false);
  const [sending, setSending] = useState(false);
  /** It waits while the person writes something, or looks at something else over the page. */
  const question = writing || starting || using || giving ? undefined : questions[0];
  const [unsent, setUnsent] = useState<string | null>(null);
  /** The file that takes the keys once it is in the list, unless the person has moved them since. */
  const [next, setNext] = useState<{
    key: string;
    from: Element | null;
    /** Its title is to be typed. */
    names?: boolean;
  } | null>(null);
  const handTo = (key: string) => setNext({ key, from: document.activeElement });
  /** The files that are being deleted. */
  const [going, setGoing] = useState<readonly string[]>([]);
  const goes = useRef(new Set<string>());

  const kinds = useMemo<FileKind[]>(() => {
    const ids = new Set((files ?? []).flatMap((f) => (f.kind ? [f.kind] : [])));
    for (const k of known ?? []) ids.delete(k.id);
    const rest = [...ids].sort().map((id) => ({ id, one: words.one, many: id }));
    return [...(known ?? []), ...rest];
  }, [files, known, words.one]);
  const kindOf = (id?: string): FileKind =>
    kinds.find((k) => k.id === id) ?? { id: id ?? ANY, ...words };

  const { listed, asides, filters } = useMemo(() => {
    const listed = (files ?? []).filter((f) => !f.aside);
    const has = new Set(listed.map((f) => f.kind));
    const asides = new Map<string, HomeFile[]>();
    for (const f of files ?? [])
      if (f.aside) asides.set(f.aside, [...(asides.get(f.aside) ?? []), f]);
    return { listed, asides, filters: kinds.filter((k) => k.make || has.has(k.id)) };
  }, [files, kinds]);
  const several = filters.length > 1;
  // The last file of a kind can go while only that kind is shown.
  const kind = several && filters.some((k) => k.id === asked) ? asked : ANY;
  const typed = useDeferredValue(files?.length === 0 ? '' : query).trim();
  // Most projects have a README. Where it cannot be opened here it is no file to begin from.
  const isNew = files?.every((f) => f.unmade) ?? false;
  const none = isNew && !typed;
  const found = useFound(typed, onSearch);
  const shown = useMemo(() => {
    // A search finds what is out of the way too.
    const of = (typed ? (files ?? []) : listed).filter((f) => !kind || f.kind === kind);
    if (!typed) return of;
    // The nearest first, as Enter opens that.
    const its = new Map(kinds.map((k) => [k.id, k]));
    const named = of
      .map((f) => ({ f, fit: fitOf(f, typed, its.get(f.kind ?? ANY)) }))
      .filter(({ fit }) => fit > 0)
      .sort((a, b) => b.fit - a.fit)
      .map(({ f }) => f);
    // Those that only have the words in their content come after the ones that are called so.
    const within = found.map((path) => of.find((f) => f.path === path));
    return [...named, ...within.filter((f): f is HomeFile => !!f && !named.includes(f))];
  }, [files, listed, kinds, kind, typed, found]);

  // It looks again when a file changes, and when the engine is back.
  const version = useMemo(() => versionOf(files ?? []), [files]);
  const looked = useInside(onFind, typed, kind, `${problem ? 'away' : ''}${version}`);
  // What was found is older than the list: a file can have gone since, or have another title.
  const inside = useMemo(() => {
    const { found } = looked;
    if (!found || !files) return looked;
    const now = new Map(files.map((f) => [keyOf(f), f]));
    const there = found.files.flatMap((f) => {
      const its = now.get(keyOf(f));
      return its ? [{ ...f, title: its.title }] : [];
    });
    return { ...looked, found: { ...found, files: there } };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- it is a new object each time
  }, [looked.found, looked.stale, looked.busy, looked.failed, looked.short, files]);
  const recent = useMemo(
    () =>
      openedLast(
        (files ?? []).filter((f) => !kind || f.kind === kind),
        RECENT,
      ),
    [files, kind],
  );

  const makes = known ? kinds.filter((k) => k.make) : [{ id: ANY, ...words, make: true }];
  /** The only kind that can be made. Its title is asked for at the top of the page. */
  const only = makes.length === 1 ? makes[0]! : null;
  const start = makes.find((k) => k.id === (picked ?? kind)) ?? makes[0];
  const name = `Title of a new ${only?.one}`;

  // With no files there is one thing to do, and the keys are in it.
  useEffect(() => {
    if (none && document.activeElement === document.body) field.current?.focus();
  }, [none]);

  /** Whether the field for a title is on the page, and not behind the button. */
  const inline = !!only || none;
  /** Whether it is there but for a search, which hides it for a while. */
  const atStart = !!only || isNew;
  const wasAtStart = useRef(atStart);
  useLayoutEffect(() => {
    // Whether the first one was made is not known yet.
    if (busy) return;
    // Another file came while the title of the first one was typed: it goes on under the button.
    if (wasAtStart.current && !atStart && title && makes.length > 1) setStarting(true);
    wasAtStart.current = atStart;
  }, [atStart, title, busy, makes.length]);

  const cards = useSteps<HTMLDivElement>(shown.length, left?.count);

  /** The quiet lines that are about what is shown now. What a search finds is with the cards. */
  const lines = useMemo(
    () =>
      typed
        ? []
        : [...asides]
            .map(([name, all]) => ({ name, files: all.filter((f) => !kind || f.kind === kind) }))
            .filter(({ files }) => files.length > 0),
    [asides, kind, typed],
  );
  const waits = useMemo(
    () =>
      typed
        ? []
        : (files ?? []).filter(
            (f) => f.href && f.waiting && waitingWords(f.waiting) && (!kind || f.kind === kind),
          ),
    [files, kind, typed],
  );
  const sum = {
    suggestions: waits.reduce((n, f) => n + (f.waiting!.suggestions ?? 0), 0),
    answers: waits.reduce((n, f) => n + (f.waiting!.answers ?? 0), 0),
  };
  const erased = onPutBack ? deleted.filter((f) => !kind || f.kind === kind) : [];
  // Where there is nothing else to see, the files behind a line are what the person came for.
  const first = files && !none && !typed && shown.length === 0 ? lines[0]?.name : undefined;
  const chosen =
    line?.name === null ||
    lines.some(({ name }) => name === line?.name) ||
    (line?.name === WAITING && waits.length > 0) ||
    (line?.name === DELETED && erased.length > 0);
  const opened = (chosen ? line!.name : first) ?? null;
  useEffect(() => {
    // It stays open when a first card comes, so that nothing goes while it is read.
    if (!chosen && first) setLine({ name: first, auto: true });
  }, [chosen, first]);
  const behind = useMemo(() => lines.find((l) => l.name === opened)?.files ?? [], [lines, opened]);
  const rows = useSteps<HTMLLIElement>(behind.length, left?.rows);
  const lineCounts: HomeLine[] = [
    ...(waits.length > 0 ? [{ name: WAITING, count: waits.length, says: waitingWords(sum) }] : []),
    ...lines.map(({ name, files }) => ({ name, count: files.length })),
    ...(erased.length > 0 ? [{ name: DELETED, count: erased.length }] : []),
  ];
  const openLine = (name: string | null) => {
    setLine({ name });
    rows.reset();
  };

  const search = (text: string) => {
    setQuery(text);
    cards.reset();
  };
  const choose = (id: string) => {
    setAsked(id);
    setPicked(null);
    if (line?.auto || line?.name === null) setLine(undefined);
    cards.reset();
    rows.reset();
  };

  // Back from a file, the page is where it was.
  const lineList = () => page.current?.querySelector('.dc-home-lines ul');
  const stay = useRef(left);
  const onLeft = useRef(left);
  const searchField = () => page.current?.querySelector<HTMLElement>('[type="search"]');
  /** Where to go once what is inside files is there, unless the person is somewhere else by then. */
  const far = useRef<{ to: number; from: number; query: string } | null>(null);
  useLayoutEffect(() => {
    if (!files || !stay.current) return;
    const { row, above } = stay.current;
    const list = lineList();
    const seen = list?.children[row];
    const settle = (frames: number) => {
      if (!list || !seen?.isConnected) return;
      const off = seen.getBoundingClientRect().top - list.getBoundingClientRect().top + above;
      if (Math.abs(off) >= 1) list.scrollTop += off;
      // The rows that come into view get their heights with the next frames, and that moves it.
      if (frames > 0) requestAnimationFrame(() => settle(frames - 1));
    };
    settle(4);
    scrollTo(0, stay.current.y);
    // What was found inside files comes later, and the page is only then as long as it was.
    const { query, y } = stay.current;
    if (query && scrollY < y - 1) far.current = { to: y, from: scrollY, query };
    keysTo(stay.current.on);
    stay.current = undefined;
    forget();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `keysTo` is a new function each time
  }, [files]);
  useLayoutEffect(() => {
    if (!inside.found) return;
    const { current: was } = far;
    if (was && was.query === query && Math.abs(scrollY - was.from) < 2) scrollTo(0, was.to);
    far.current = null;
    // A place inside a file had the keys, and is there only now. They go back once, not at each answer.
    if (onLeft.current?.query === query) keysTo(onLeft.current.on);
    if (!inside.busy) onLeft.current = undefined;
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `keysTo` is a new function each time
  }, [inside.found, inside.busy, query]);
  /** Gives the keys back, unless the person has put them somewhere. */
  const keysTo = (on: Left['on']) => {
    if (!on || document.activeElement !== document.body) return;
    const to =
      on === 'search'
        ? searchField()
        : [...page.current!.querySelectorAll<HTMLElement>('a[href]')].find(
            (a) => a.getAttribute('href') === on.href,
          );
    if (!to) return;
    to.focus({ preventScroll: true });
    onLeft.current = undefined;
  };
  const leave = () => {
    const has = document.activeElement;
    const href = (has?.closest('[data-file]')?.querySelector('a[href]') ?? has)?.getAttribute(
      'href',
    );
    const list = lineList();
    const top = list?.getBoundingClientRect().top ?? 0;
    const seen = [...(list?.children ?? [])].map((row) => row.getBoundingClientRect());
    const row = Math.max(
      seen.findIndex((r) => r.bottom > top),
      0,
    );
    const now: Left = {
      query,
      count: cards.count,
      line,
      rows: rows.count,
      row,
      above: seen[row] ? top - seen[row].top : 0,
      y: scrollY,
      // The files opened last go with the keys, so those are back in the search.
      on: has?.closest('.dc-home-search') ? 'search' : href ? { href } : undefined,
    };
    history.replaceState({ ...history.state, [LEFT]: now }, '');
  };

  /** The keys go to where a new file begins, or else to the search. */
  const toStart = () => {
    const to =
      field.current ??
      page.current?.querySelector<HTMLElement>(
        'header button:not(.dc-ask-button), [type="search"]',
      );
    to?.focus();
  };
  const card = (key: string) =>
    page.current?.querySelector<HTMLElement>(`[data-file="${CSS.escape(key)}"] .dc-file-open`);
  const { count: cardCount, reach: reachCard } = cards;
  const { count: rowCount, reach: reachRow } = rows;
  useLayoutEffect(() => {
    if (!next) return;
    const has = document.activeElement;
    const moved = has && has !== document.body && has !== next.from;
    const to = card(next.key);
    if (!to && (!moved || next.names)) {
      const place = shown.findIndex((f) => keyOf(f) === next.key);
      if (place >= cardCount) reachCard(place);
      const row = behind.findIndex((f) => keyOf(f) === next.key);
      if (row >= rowCount) reachRow(row);
      if (row >= 0 || next.names) return;
      const hidden = place < 0 && files?.find((f) => f.aside && keyOf(f) === next.key);
      if (!hidden) return;
      setNext(null);
      setSaid(`${called(hidden)} is under “${hidden.aside}”.`);
      return toStart();
    }
    setNext(null);
    if (next.names) setNaming(next.key);
    else if (!moved) to?.focus();
  }, [next, naming, shown, behind, files, cardCount, rowCount, reachCard, reachRow]);

  // Pictures that did not come are asked for again once the files can be reached again.
  const [round, setRound] = useState(0);
  const away = !!problem;
  const wasAway = useRef(away);
  useEffect(() => {
    if (wasAway.current && !away) {
      setRound((n) => n + 1);
      setBlocked(false);
      if (stopped.current) {
        setFailed(null);
        setRefused(null);
      }
    }
    wasAway.current = away;
  }, [away]);

  /** Why something could not be done, or null once it is. */
  const attempt = async (work: () => Promise<void>): Promise<string | null> => {
    setFailed(null);
    setSaid(null);
    try {
      await work();
      return null;
    } catch (why) {
      stopped.current = why instanceof Away;
      return why instanceof Error ? why.message : String(why);
    }
  };
  /** The same, said on the page, with the name of the file that it is about. */
  const act = (
    work: () => Promise<void>,
    file?: () => { title: string; path: string } | undefined,
  ) =>
    attempt(work).then((why) => {
      const its = file?.();
      if (why) setFailed(its ? why.replace(/^It (?=was|did)/, () => `${called(its)} `) : why);
    });
  // The browser can bring the page back as it was.
  useEffect(() => {
    const back = (e: PageTransitionEvent) => {
      setBusy(false);
      setGiving(null);
      // It is as it was left already.
      if (e.persisted) forget();
    };
    addEventListener('pageshow', back);
    return () => removeEventListener('pageshow', back);
  }, []);
  const make = async (title: string, kind: string, given: Given) => {
    setRefused(null);
    setUntitled(!title);
    if (!title) return;
    setBusy(true);
    // The page goes to the new file, and until it has gone a second press makes no other.
    const isMade = made?.title === title && made.kind === kind;
    const why = await attempt(async () => {
      if (!fromFiles || (!given.files.length && !isMade)) return onNew(title, kind);
      try {
        await checkThere(given);
        await fromFiles.onStart(title, kind, given, setDoing);
      } catch (why) {
        if (why instanceof Halfway) setMade({ title, kind, href: why.href });
        throw why;
      }
    });
    setDoing(null);
    setRefused(why);
    if (why) return setBusy(false);
    setMade(null);
    setTitle('');
    setGiven(NOTHING_GIVEN);
    setUngiven(null);
  };
  const give = (files: File[], folders?: string[]) => {
    if (busy) return;
    const { added, why } = sift(given.files, files, folders);
    setUngiven(why);
    if (!added.length) return;
    setGiven({ ...given, files: [...given.files, ...added] });
    for (const { id, bytes } of added)
      void noteOn(bytes!).then((note) => {
        if (!note) return;
        const noted = (all: typeof given.files) =>
          all.map((f) => (f.id === id ? { ...f, note } : f));
        setGiven((given) => ({ ...given, files: noted(given.files) }));
      });
  };
  const pick = (named: NamedFile) => {
    const { files } = given;
    if (files.some((f) => f.path === named.path)) return;
    const full = files.length >= MOST;
    setUngiven(full ? TOO_MANY : null);
    if (!full) setGiven({ ...given, files: [...files, givenByName(named)] });
  };
  const takers = onBring ? makes.filter((k) => k.brings) : NO_KINDS;
  const chooser = useRef<HTMLInputElement>(null);
  /** Has the person choose a file of another program for this kind. */
  const chooseFile = (kind: FileKind) => {
    const input = chooser.current!;
    input.accept = kind.brings!.endings.join(',');
    // The same one can be chosen again.
    input.value = '';
    input.click();
  };
  const bring = async (given: File[], folders: string[] = []) => {
    const [file, more] = given;
    const [folder] = folders;
    if (!(file || folder) || busy) return;
    setRefused(null);
    setBusy(true);
    const why = await attempt(async () => {
      if (folder)
        throw new Error(
          `Nothing was opened. ${called({ title: folder, path: '' })} is a folder. Drop one file instead.`,
        );
      if (!file || more) throw new Error('Nothing was opened. Drop one file at a time.');
      const taker = takerOf(file, takers);
      if ('why' in taker) throw new Error(taker.why);
      setSaid(`Opening ${called({ title: file.name, path: '' })}…`);
      await onBring!(file, taker.kind.id);
    });
    if (!why) return;
    setSaid(null);
    setFailed(why);
    setBusy(false);
  };
  /** Whether the form that files can be given in is there. */
  const gives = !!fromFiles && (starting || (none && makes.length > 1));
  const dragged = useDropped(takers.length > 0 || gives, (all, place, folders) => {
    if (place === 'form') give(all, folders);
    else if (takers.length) void bring(all, folders);
    else setSaid(`Nothing was opened. Drop files in the form for ${THE_AI} to work from them.`);
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!title.trim()) field.current!.focus();
    // What is in the form for files is not to be seen here, so it has no part in this.
    void make(title.trim(), only!.id, NOTHING_GIVEN);
  };
  /** Begin a new file of this kind: the keys go to its title. */
  const begin = (id: string) => {
    setPicked(id);
    if (inline) field.current?.focus();
    else setStarting(true);
  };
  /** Whether the keys are still where a command for the file left them, and not somewhere the person went. */
  const stays = (key: string, from: Element | null) => {
    const has = document.activeElement;
    return (
      !has ||
      has === document.body ||
      has === from ||
      !!has.closest(`[data-file="${CSS.escape(key)}"], .dc-home-notes`)
    );
  };
  /** Whatever is searched for or filtered by, this file is to be seen. */
  const reveal = (file: Tracked | DeletedFile | HomeFile) => {
    // Where the search finds it, that stays.
    const as: HomeFile = { ...listing(file), title: file.title };
    if (typed && (!kind || file.kind === kind) && fitOf(as, typed, kindOf(file.kind)) > 0) return;
    // Without the search it would be behind its line again.
    if (typed && 'aside' in file && file.aside) return;
    search('');
    if (kind && file.kind !== kind) choose(ANY);
  };
  /** As the list has it now, for what the page is given to do with it. */
  const listing = ({ kind, path, title }: Tracked): HomeFile =>
    files?.find((f) => keyOf(f) === at(kind, path)) ?? { kind, path, title, about: '' };
  /** Does something for a file that is on its way out, shows that, and says so where it takes long. */
  const leaving = async <T,>(file: HomeFile, saying: string, work: () => Promise<T>) => {
    const key = keyOf(file);
    goes.current.add(key);
    setGoing([...goes.current]);
    const slow = setTimeout(() => setSaid(saying), SLOW);
    try {
      return await work();
    } finally {
      clearTimeout(slow);
      setSaid((said) => (said === saying ? null : said));
      goes.current.delete(key);
      setGoing([...goes.current]);
    }
  };
  /** Deletes a file. A canvas that has it open closes it first, which can take a moment. */
  const erase = (file: HomeFile): Promise<Removed> =>
    leaving(file, `Deleting ${called(file)}…`, async () => {
      const how = await onDelete!(file);
      return typeof how === 'function' ? { back: how } : how;
    });
  /** The files that the person said can go although others use them. Redo does not ask again. */
  const agreed = useRef(new Set<string>());
  /** Whether a file can go: at once where no other uses it, and else when the person says so. */
  const mayGo = async (file: HomeFile, isTakenBack: () => boolean): Promise<boolean> => {
    if (!onUsed) return true;
    let usage: Usage;
    try {
      usage = await leaving(file, `Looking for files that use ${called(file)}…`, () =>
        onUsed(file),
      );
    } catch {
      // It can come back, so that is no reason to keep it.
      if (isTakenBack()) return false;
      setUnsure({ key: keyOf(file), text: 'Whether other files use it could not be read.' });
      return true;
    }
    // Undo came before the answer.
    if (isTakenBack()) return false;
    const unread = saysUnread(usage, kindOf);
    setUnsure(unread ? { key: keyOf(file), text: `${unread}, ${saysUnknown(usage)}.` } : null);
    if (usage.used.length === 0) return true;
    return new Promise((done) => {
      const question = {
        file,
        usage,
        answer: (deletes: boolean) => {
          setQuestions((all) => all.filter((one) => one !== question));
          if (deletes) agreed.current.add(keyOf(file));
          done(deletes);
        },
      };
      // One after the other, where two files go at once.
      setQuestions((all) => [...all, question]);
    });
  };
  const [, drawAgain] = useReducer((n: number) => n + 1, 0);
  const hands = {
    rename: (file: Tracked, title: string) => onRename!(listing(file), title),
    remove:
      onDelete &&
      (async (file: Tracked) =>
        agreed.current.has(keyOf(file)) || (await mayGo(listing(file), () => false))
          ? erase(listing(file))
          : undefined),
  };
  const puts = !!onPutBack;
  const [steps] = useState(() => new Undoing(drawAgain, hands));
  steps.hands = hands;
  useLayoutEffect(() => {
    if (!files) return;
    steps.sync(files, puts ? deleted : undefined);
  }, [steps, files, deleted, puts]);
  const copy = (file: HomeFile) => {
    const from = document.activeElement;
    void act(
      async () => {
        const path = await steps.copy(file, onCopy!(file));
        reveal(file);
        if (stays(keyOf(file), from)) handTo(at(file.kind, path));
      },
      () => file,
    );
  };
  /** The keys go to the file beside one that goes, unless the person has moved them. */
  const besideOf = (file: { kind?: string; path: string }) => {
    const key = keyOf(file);
    const from = document.activeElement;
    const among = [shown, behind].find((all) => all.some((f) => keyOf(f) === key)) ?? [];
    const place = among.findIndex((f) => keyOf(f) === key);
    const beside = among[place + 1] ?? among[place - 1];
    return () => {
      if (!stays(key, from)) return;
      const to = beside && card(keyOf(beside));
      setNext(null);
      if (to) to.focus();
      else if (beside) handTo(keyOf(beside));
      else toStart();
    };
  };
  const remove = (file: HomeFile) => {
    const key = keyOf(file);
    if (goes.current.has(key) || questions.some((one) => keyOf(one.file) === key)) return;
    const goOn = besideOf(file);
    // It is the last thing that was done from the start, so that Undo is about it while files are read.
    const isTakenBack = () =>
      steps.done.some((s) => s.what === 'delete' && !!s.claimed && keyOf(s.file) === key);
    const gone = async () => {
      if (!(await mayGo(file, isTakenBack))) throw KEPT;
      return erase(file);
    };
    void act(
      async () => {
        try {
          await steps.remove(file, gone());
        } catch (why) {
          if (why === KEPT) return;
          throw why;
        }
        setNoted(true);
        goOn();
      },
      () => file,
    );
  };
  /** A file is back, and gets the keys if they are free. Where another has its place, that is said. */
  const isBack = (file: Tracked | DeletedFile, was: string, from: Element | null) => {
    const { kind, path } = file;
    const free = stays(at(kind, was), from) || stays(at(kind, path), from);
    reveal(file);
    if (path !== was) setSaid(`${called(file)} is now ${path}, since its place was taken.`);
    if (free) handTo(at(kind, path));
  };
  const [last, lastUndone] = [steps.next(steps.done), steps.next(steps.undone)];
  /** Takes back the last thing that was done, or this one, or does again what was taken back. */
  const turnBack = (undoes: boolean, step = undoes ? last : lastUndone) => {
    if (!step) return;
    const from = document.activeElement;
    const goOn = besideOf(step.file);
    const { file, what } = step;
    void act(
      async () => {
        const out = await (undoes ? steps.undo(step) : steps.redo());
        if (!out) return;
        const name = called({ path: file.path, title: listing(file).title });
        if (out.kept === 'newer')
          setSaid(`${name} got that title after you renamed it, so it keeps it.`);
        else if (out.kept === 'untitled')
          setSaid(`${name} had no title that this page knew of before, so this cannot be undone.`);
        else if (out.kept === 'copy')
          setSaid('A copy cannot be taken back here. Delete it where its folder is.');
        // The person said so just now.
        else if (out.kept === 'wanted') return;
        else if (file.gone) {
          if (what === 'delete') setNoted(true);
          else
            setSaid(
              `The copy ${name} was taken back.${onPutBack ? ' It is under “Deleted”.' : ''}`,
            );
          goOn();
        } else {
          const title = what === 'rename' ? (undoes ? step.before : step.after) : undefined;
          isBack({ ...file, title: title ?? file.title }, out.from, from);
          if (what !== 'delete') return;
          setOver(step);
          setTimeout(() => setOver((over) => (over === step ? null : over)), LINGER);
        }
      },
      () => ({ path: file.path, title: listing(file).title }),
    );
  };
  const undo = (step?: Step) => turnBack(true, step);
  const putBack = (file: DeletedFile) => {
    const from = document.activeElement;
    void act(
      async () => {
        const path = await steps.putBack(file, () => onPutBack!(file));
        if (path) isBack({ ...file, path }, file.path, from);
      },
      () => file,
    );
  };
  const note = noted
    ? (over ?? steps.done.findLast((s) => s.what === 'delete' && s.back))
    : undefined;

  /** The files that can show a part of another. */
  const holders = useMemo(
    () =>
      placing ? (files ?? []).filter((f) => f.href && !f.problem && kindOf(f.kind).holds) : [],
    // eslint-disable-next-line react-hooks/exhaustive-deps -- kindOf only reads the kinds
    [files, kinds, !!placing],
  );
  const [renames, copies, deletes] = [!!onRename, !!onCopy, !!onDelete];
  const [tells, places] = [!!onUsed, holders.length > 0];
  const can = useMemo(
    () =>
      (['rename', 'copy', 'used', 'place', 'delete'] as const).filter(
        (act): act is PageAct =>
          ({ rename: renames, copy: copies, used: tells, place: places, delete: deletes })[act],
      ),
    [renames, copies, tells, places, deletes],
  );
  /** Send a request to Claude. The words stay until it has gone. */
  const send = async () => {
    setSending(true);
    const { text, file, begins, files } = drafted.current;
    const from = begins || files ? { begins, files } : undefined;
    const sent = attempt(() => asking!.onAsk(text.trim(), file ?? undefined, from));
    onItsWay.current = sent;
    const why = await sent;
    setSending(false);
    setUnsent(why);
    if (why) return;
    setDraft({ text: '', file: null });
    setWriting(false);
    // The card that says how it stands is at the top.
    page.current?.scrollIntoView({ block: 'start' });
  };
  const write = (file: AskedFile | null) => {
    const isSame = file && draft.file && keyOf(file) === keyOf(draft.file);
    setDraft({ ...draft, file, begins: isSame ? draft.begins : undefined });
    setUnsent(null);
    setWriting(true);
    // The field is under its button in the header, which can be far up.
    page.current?.querySelector('header')?.scrollIntoView({ block: 'nearest' });
  };
  const takeBack = (ask: Ask) =>
    void act(async () => {
      const had = await asking!.onTakeBack(ask);
      if (had) setSaid(`${THE_AI_FIRST} has that already, so it was not taken back.`);
      if (had !== false) return;
      // The field is about to be emptied when its words are on their way.
      await onItsWay.current;
      // Claude never had it, so its words are the person's to change, after any that are being typed.
      const { text, file } = drafted.current;
      const { begins, files } = ask;
      const now = text.trim()
        ? { ...drafted.current, text: `${text.trimEnd()}\n\n${inFull(ask, file)}` }
        : { text: ask.text, file: ask.file ?? null, begins, files };
      setDraft(now);
      setUnsent(null);
      setWriting(true);
    });
  /** A request with the file it is about in words, where nothing else says so. */
  const inFull = (ask: Ask, known?: AskedFile | null) => {
    const { file } = ask;
    const isKnown = file && known && keyOf(known) === keyOf(file);
    const one = kinds.find((k) => k.id === file?.kind)?.one;
    return inWords(isKnown ? { ...ask, file: undefined } : ask, one);
  };
  const copyText = (text: string) =>
    void navigator.clipboard.writeText(text).then(
      () => setSaid('Copied. Paste it in Claude Code.'),
      () => setSaid(`It could not be copied. Say this in Claude Code: ${text}`),
    );

  /** Whether the page can go to a file. If not it says why, as the browser would only have an error. */
  const reaches = async () => {
    if (!problem || !onReach || (await onReach())) return true;
    setFailed(null);
    setBlocked(true);
    return false;
  };
  const to = async (href: string, newTab?: boolean) => {
    if (!(await reaches())) return;
    if (newTab) return void window.open(href, '_blank', 'noopener');
    leave();
    goTo(href);
  };
  const follow = (e: MouseEvent, file: HomeFile) => {
    const newTab = e.ctrlKey || e.metaKey || e.shiftKey || e.altKey;
    if (problem && onReach) {
      e.preventDefault();
      void to(file.href!, newTab);
    } else if (!newTab) leave();
  };
  // Enter in the search opens the first file that was found, once it is known what that is.
  const [pressed, setPressed] = useState<string | null>(null);
  useEffect(() => {
    if (pressed === null) return;
    if (pressed !== query) return setPressed(null);
    if (!files || typed !== query.trim()) return;
    const first = shown.find((f) => f.href && !f.problem);
    const place = inside.stale ? undefined : inside.found?.files[0]?.places[0];
    if (!first && !place && inside.busy) return;
    setPressed(null);
    const href = first?.href ?? place?.href;
    if (href) void to(href);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `to` is a new function each time
  }, [pressed, query, typed, files, shown, inside]);
  const now: CardActs = {
    follow,
    open: (file, newTab) => void to(file.href!, newTab),
    rename: (file) => {
      const key = keyOf(file);
      if (card(key)) return setNaming(key);
      // From the command menu it can be one that is not shown now.
      search('');
      if (kind && file.kind !== kind) choose(ANY);
      if (file.aside) openLine(file.aside);
      setNext({ key, from: null, names: true });
    },
    named: (file, title, byKey) => {
      if (byKey) handTo(keyOf(file));
      setNaming(null);
      if (title && title !== file.title)
        void act(
          () => steps.rename(file, title, onRename!(file, title)),
          () => file,
        );
    },
    copy,
    ask: (file) => {
      if (!asking) return copyText(file.ask!);
      void act(async () => {
        await asking.onAsk(file.ask!);
        setSaid(
          `${THE_AI_FIRST} is asked about ${called(file)}. The answer comes at the top of this page.`,
        );
      });
    },
    askAbout: ({ kind, path, title }) => write({ kind, path, title }),
    tell: (file) =>
      setSaid(
        `${called(file)} cannot be opened from here yet. ${file.ask ? `Ask ${THE_AI} to open it: its button ${asking ? 'sends' : 'copies'} what to say.` : `Ask ${THE_AI} to open it.`}`,
      ),
    remove,
    used: (file) => {
      const asked = { file, usage: null, problem: null };
      setUsing(asked);
      const tell = (more: { usage?: Usage; problem?: string }) =>
        // Another may be asked about by now, or none.
        setUsing((using) => (using === asked ? { ...asked, ...more } : using));
      onUsed!(file).then(
        (usage) => tell({ usage }),
        (why: unknown) => tell({ problem: why instanceof Error ? why.message : String(why) }),
      );
    },
    place: setGiving,
  };
  const latest = useRef(now);
  latest.current = now;
  const [acts] = useState<CardActs>(() => ({
    follow: (e: MouseEvent, file) => latest.current.follow(e, file),
    open: (file, newTab) => latest.current.open(file, newTab),
    rename: (file) => latest.current.rename(file),
    named: (...all) => latest.current.named(...all),
    copy: (file) => latest.current.copy(file),
    ask: (file) => latest.current.ask(file),
    askAbout: (file) => latest.current.askAbout(file),
    tell: (file) => latest.current.tell(file),
    remove: (file) => latest.current.remove(file),
    used: (file) => latest.current.used(file),
    place: (file) => latest.current.place(file),
  }));

  /** The file that has the keys, or had them last. The command menu has what can be done with it. */
  const [current, setCurrent] = useState<string | null>(null);
  const [menu, setMenu] = useState(false);
  const [sheet, setSheet] = useState(false);
  const step = (what?: Step['what']) =>
    ({ rename: ' rename', copy: ' duplicate', delete: ' delete' })[what!] ?? '';
  const small = { size: 16, 'aria-hidden': true } as const;
  const undoes: Command = {
    ...offer('undo', `Undo${step(last?.what)}`, () => undo(), {
      icon: <Undo2 {...small} />,
      enabled: !!last,
    }),
    group: 'Edit',
    once: true,
    keys: 'Mod-Z',
    // In a field with words it is for the words, and in the title of a card always.
    whileTyping: (at) => !!last && emptied(at),
  };
  const redoes: Command = {
    ...offer('redo', `Redo${step(lastUndone?.what)}`, () => turnBack(false), {
      icon: <Redo2 {...small} />,
      enabled: !!lastUndone,
    }),
    group: 'Edit',
    once: true,
    keys: 'Mod-Shift-Z',
    alsoKeys: ['Mod-Y'],
    whileTyping: (at) => !!lastUndone && emptied(at),
  };
  const begins = makes.map((k) =>
    offer(`new-${k.id}`, `New ${k.one}`, () => begin(k.id), { icon: <Plus {...small} /> }),
  );
  const opens = takers.map((k) =>
    offer(`open-${k.id}`, `Open ${k.brings!.one}`, () => chooseFile(k), {
      icon: <FileInput {...small} />,
      enabled: !busy,
    }),
  );
  /** The file that has the keys, which a request is about. */
  const atHand = (): AskedFile | null => {
    const { file: card, about } =
      document.activeElement?.closest<HTMLElement>('[data-file], [data-about]')?.dataset ?? {};
    const file = files?.find((f) => keyOf(f) === (card ?? about));
    return file ? { kind: file.kind, path: file.path, title: file.title } : null;
  };
  const asks: Command[] = asking
    ? [
        {
          ...offer('ask-claude', AI_COMMANDS.ask, () => write(atHand()), {
            icon: <Sparkles {...small} />,
          }),
          keys: 'Alt-A',
          // In the search it types nothing that is looked for, and an empty title has the keys on a new page.
          whileTyping: (at) => at.matches('[type="search"]') || emptied(at),
        },
      ]
    : [];
  const finds =
    files &&
    (none
      ? files.length >= MANY || (files.length > 0 && !!(kind || query))
      : onFind || listed.length >= MANY || several || asides.size > 0 || query);
  const more = [
    { ...offer('commands', 'Command menu', () => setMenu(true)), keys: 'Mod-K', whileTyping: true },
    {
      ...offer('keys', 'Keyboard shortcuts', () => setSheet(true)),
      keys: 'Mod-/',
      whileTyping: true,
    },
  ];
  const pageCommands: Command[] = [
    undoes,
    redoes,
    ...begins.map((c) => ({ ...c, group: 'New', keywords: ['start', 'create', 'add', 'make'] })),
    ...opens.map((c) => ({ ...c, group: 'New', keywords: ['import', 'upload', 'convert'] })),
    ...asks.map((c) => ({
      ...c,
      group: AI,
      keywords: ['claude', 'request', 'question', 'prompt'],
    })),
    ...(several ? [{ id: ANY, many: 'all files' }, ...filters] : []).map((k) => ({
      ...offer(`show-${k.id}`, `Show ${k.many}`, () => choose(k.id)),
      group: 'Show',
      keywords: ['filter', 'kind', 'only'],
      checked: k.id === kind,
    })),
    ...(finds
      ? [
          {
            ...offer('search', `Search ${words.many}`, () =>
              page.current?.querySelector<HTMLElement>('[type="search"]')?.focus(),
            ),
            group: 'Show',
            keywords: ['find'],
          },
        ]
      : []),
    ...lineCounts.map(({ name }) => ({
      ...offer(`line-${name}`, `Show “${name}”`, () => openLine(name === opened ? null : name)),
      group: 'Show',
      checked: name === opened,
    })),
    ...more.map((c) => ({ ...c, group: 'Help' })),
  ];
  useCommandKeys(pageCommands);
  const held = files?.find((f) => keyOf(f) === current);
  // With no file there is nothing to do with one, and the sheet has the keys all the same.
  const ofFile = commandsOf({
    file: held ?? { path: '', title: '', about: '', href: '#' },
    can,
    asks: !!asking,
    acts,
  })
    .flat()
    .map((c) => ({ ...c, group: held ? `File ${called(held)}` : 'File', enabled: !!held }));
  const commands = [...ofFile, ...pageCommands];

  const finder: FileFinder | undefined = onFind && {
    // The list changes while the menu is open, so it is asked for again.
    list: () => Promise.resolve({ files: files ?? [], kinds, unfinished: true }),
    inside: onFind,
    open: (href) => void to(href),
  };
  const many = kind ? kindOf(kind).many : (only && known && none ? only : words).many;
  const unmade = makes.length > 0 ? eitherOf(makes.map((k) => k.many)) : many;
  const form = {
    kinds: makes,
    kind: start!,
    onKind: setPicked,
    busy,
    refused,
    onMake: (title: string, kind: string) => void make(title, kind, given),
    onChoose: chooseFile,
    untitled,
    title,
    onTitle: type,
    onLeaveTitle: leaveTitle,
    giving: fromFiles && {
      given,
      onGiven: setGiven,
      onAdd: give,
      onNamed: fromFiles.onNamed,
      onPick: pick,
      problem: ungiven,
      over: dragged === 'form',
    },
    doing,
    made: made && made.title === title.trim() && made.kind === start?.id ? made.href : null,
    onOpenMade: (href: string) => void to(href),
  };
  const openForm = (open: boolean) => {
    setStarting(open);
    if (open) return;
    setPicked(null);
    setUntitled(false);
  };
  /** The form may have gone before the answer came. */
  const formShown = starting || (none && makes.length > 1);
  const wrong = failed ?? ((blocked && problem) || (formShown ? null : refused));
  // Files that belong to another canvas are no beginning. This says what is.
  const missing = makes.filter(
    (k) => (!kind || k.id === kind) && ![...asides.values()].flat().some((f) => f.kind === k.id),
  );
  const began =
    known && files && !none && !typed && listed.every((f) => kind && f.kind !== kind)
      ? eitherOf(missing.map((k) => k.many))
      : '';
  /** What a card and a row are given alike. */
  const shared = (file: HomeFile) => {
    const { one, icon, whole } = kindOf(file.kind);
    const key = keyOf(file);
    return {
      file,
      one,
      icon,
      whole,
      can,
      asks: !!asking,
      naming: naming === key,
      going: going.includes(key),
      acts,
    };
  };
  return (
    <PageMenu groups={[[undoes, redoes], [...begins, ...opens], asks, more]}>
      <main
        ref={page}
        className="dc-home"
        data-empty={none || undefined}
        onKeyDown={(e) => {
          // Up and Down go through what a search found, and from the first back to the search.
          const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
          const links = [...page.current!.querySelectorAll<HTMLElement>(FOUND)];
          const at = links.indexOf(e.target as HTMLElement);
          if (!typed || !step || at < 0 || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
          e.preventDefault();
          (at + step < 0 ? searchField() : links[at + step])?.focus();
        }}
        onFocus={(e) => {
          const file = e.target.closest<HTMLElement>('[data-file]');
          if (file) setCurrent(file.dataset.file!);
        }}
      >
        {takers.length > 0 && (
          <input
            ref={chooser}
            type="file"
            hidden
            onChange={(e) => void bring([...(e.target.files ?? [])])}
          />
        )}
        {dragged === 'page' && (
          <div className="dc-home-drop" data-beside={starting || undefined} aria-hidden="true">
            <p>
              <FileInput size={24} />
              <span>
                {takers.length > 0 &&
                  `Drop ${takers.map((k) => `${k.brings!.one} to open it as a ${k.one}`).join(', or ')}. `}
                {gives && `Drop files in the form for ${THE_AI} to work from them.`}
              </span>
            </p>
          </div>
        )}
        <header>
          <h1>{heading}</h1>
          {none && (
            <p className="dc-home-none">
              There are no {files?.length ? unmade : many} in this project yet.{' '}
              {makes.length > 0
                ? `Give one a title to begin, or ask ${THE_AI} to make one.`
                : `Ask ${THE_AI} to make one.`}
            </p>
          )}
          {only && (
            <form onSubmit={submit}>
              <input
                ref={field}
                className="dc-field"
                aria-label={name}
                placeholder={name}
                maxLength={200}
                aria-invalid={untitled || undefined}
                value={title}
                onChange={(e) => type(e.target.value)}
                onBlur={leaveTitle}
              />
              <Button type="submit" variant={none ? 'primary' : 'secondary'} disabled={busy}>
                <Plus size={16} aria-hidden="true" />
                New {only.one}
              </Button>
              {takers[0] && <ChooseButton kind={takers[0]} busy={busy} onChoose={chooseFile} />}
              {untitled && !starting && <p role="alert">{UNTITLED}</p>}
            </form>
          )}
          {only && fromFiles && files && (
            <NewFileButton {...form} beside open={starting} onOpen={openForm} />
          )}
          {asking && (
            <AskClaudeButton
              open={writing}
              onOpen={(open) => (open ? write(draft.file) : setWriting(false))}
              text={draft.text}
              // Emptied, it is another request, and by then the file may not be new any more.
              onText={(text) =>
                setDraft({ ...draft, text, begins: text.trim() ? draft.begins : undefined })
              }
              file={draft.file}
              onFile={(file) => setDraft({ ...draft, file, begins: undefined })}
              files={draft.files}
              onNoFiles={() => setDraft({ ...draft, files: undefined })}
              busy={sending}
              refused={unsent}
              onAsk={() => void send()}
            />
          )}
          {/* Not before the files are known: with none, the form is on the page itself. */}
          {makes.length > 1 && none && <NewFileForm {...form} field={field} />}
          {makes.length > 1 && files && !none && (
            <NewFileButton {...form} open={starting} onOpen={openForm} />
          )}
        </header>
        {asking && (
          <Asks
            asks={asking.asks}
            onAgain={(ask) => void act(() => asking.onAgain(ask))}
            onForget={(ask) => void act(() => asking.onForget(ask))}
            onTakeBack={takeBack}
            onCopy={(ask) => copyText(inFull(ask))}
          />
        )}
        {finds && (
          <div className="dc-home-find">
            <HomeSearch
              label={`Search ${words.many}`}
              value={query}
              onChange={search}
              recent={recent}
              kinds={kinds}
              onFollow={acts.follow}
              onEnter={() => setPressed(query)}
              onLeave={() => setPressed(null)}
              onDown={() => page.current?.querySelector<HTMLElement>(FOUND)?.focus()}
            />
            {several && (
              <div className="dc-mode-switch" role="group" aria-label="Kind of file">
                {[{ id: ANY, many: 'all' }, ...filters].map((k) => (
                  <button
                    key={k.id}
                    type="button"
                    className="dc-mode-item"
                    data-state={k.id === kind ? 'on' : 'off'}
                    aria-pressed={k.id === kind}
                    onClick={() => choose(k.id)}
                  >
                    {capital(k.many)}
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
        {problem && (
          <p className="dc-home-note" role="alert">
            {problem}
          </p>
        )}
        <div className="dc-home-notes">
          {wrong && (
            <p role="alert">
              <span>{wrong}</span>
              <IconButton
                label="Close"
                size="sm"
                onClick={() =>
                  failed ? setFailed(null) : blocked ? setBlocked(false) : setRefused(null)
                }
              >
                <X size={16} aria-hidden="true" />
              </IconButton>
            </p>
          )}
          <div role="status">
            {said && (
              <p>
                <span>{said}</span>
                <IconButton label="Close" size="sm" onClick={() => setSaid(null)}>
                  <X size={16} aria-hidden="true" />
                </IconButton>
              </p>
            )}
            {note && (
              <p>
                <span>
                  {called(note.file)} was deleted.
                  {unsure?.key === keyOf(note.file) && ` ${unsure.text}`}
                </span>
                <Button
                  size="sm"
                  onClick={() => undo(note)}
                  disabled={note === over || note.claimed}
                >
                  Undo
                </Button>
                <IconButton label="Close" size="sm" onClick={() => setNoted(false)}>
                  <X size={16} aria-hidden="true" />
                </IconButton>
              </p>
            )}
          </div>
        </div>
        {began && (
          <p className="dc-home-none dc-home-began">
            {`There are no ${began} in this project yet. Press New ${only?.one ?? words.one}${asking ? `, or ask ${THE_AI} to make one` : ' to make one'}.`}
          </p>
        )}
        <HomeLines lines={lineCounts} open={opened} onOpen={openLine}>
          {opened === WAITING &&
            waits.map((file) => (
              <WaitingRow
                key={keyOf(file)}
                file={file}
                kind={kindOf(file.kind)}
                onFollow={acts.follow}
              />
            ))}
          {opened === DELETED &&
            erased.map((file) => (
              <DeletedRow
                key={file.id}
                file={file}
                kind={kindOf(file.kind)}
                kinds={several}
                onPutBack={putBack}
              />
            ))}
          {behind.slice(0, rows.count).map((file) => (
            <FileRow key={keyOf(file)} {...shared(file)} />
          ))}
          {rows.more && <li ref={rows.end} aria-hidden="true" />}
        </HomeLines>
        {!none &&
          files &&
          !(began && lines.length === 0) &&
          shown.length === 0 &&
          behind.length === 0 &&
          !inside.busy &&
          !inside.failed &&
          !inside.found?.files.length && (
            <p className="dc-home-none">
              {typed
                ? `No ${many} match.`
                : lines.length > 0
                  ? `The ${many} of this project are under ${lines.map((l) => `“${l.name}”`).join(' and ')}.`
                  : `There are no ${many} in this project yet.`}
            </p>
          )}
        <ul className="dc-home-files">
          {shown.slice(0, cards.count).map((file) => (
            <FileCard
              key={keyOf(file)}
              {...shared(file)}
              kinds={several || !!file.aside}
              round={round}
            />
          ))}
        </ul>
        {cards.more && <div ref={cards.end} />}
        {typed && onFind && (
          <FoundInside
            {...inside}
            kinds={kinds}
            onFollow={(e, { kind, path, title }, href) =>
              acts.follow(e, { kind, path, title, href, about: '' })
            }
            head={(one) => {
              const key = keyOf(one);
              const file = files?.find((f) => keyOf(f) === key);
              // With a card on the page it would be there twice.
              return file && !shown.includes(file) ? <FileHead {...shared(file)} /> : null;
            }}
          />
        )}
      </main>
      {using && (
        <UsedInDialog
          {...using}
          kindOf={kindOf}
          onFollow={(e, href) => follow(e, { ...using.file, href })}
          onClose={() => setUsing(null)}
        />
      )}
      {question && (
        <DeleteUsedDialog
          key={keyOf(question.file)}
          file={question.file}
          usage={question.usage}
          kindOf={kindOf}
          onAnswer={question.answer}
        />
      )}
      {giving && placing && (
        <PlaceInDialog
          file={giving}
          into={holders.filter((f) => keyOf(f) !== keyOf(giving))}
          kindOf={kindOf}
          placing={{
            ...placing,
            place: async (...all) => {
              leave();
              try {
                await placing.place(...all);
              } catch (why) {
                forget();
                throw why;
              }
            },
          }}
          onClose={() => setGiving(null)}
        />
      )}
      <CommandMenu commands={commands} files={finder} open={menu} onOpenChange={setMenu} />
      <ShortcutSheet commands={commands} open={sheet} onOpenChange={setSheet} />
    </PageMenu>
  );
}
