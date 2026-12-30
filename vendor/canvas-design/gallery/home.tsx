import { useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import '../src/styles/index.css';
import {
  begun,
  CanvasShell,
  CommandMenu,
  Halfway,
  FilesHome,
  projectFiles,
  TitleField,
  TooltipProvider,
  useAllFiles,
  type DeletedFile,
  type FileKind,
  type HomeFile,
  type Placing,
  type Usage,
} from '../src';
import { offer } from '../src/commands';
import { Button } from '../src/components/Button';
import type { Ask, Asking } from '../src/patterns/AskClaude';
import { Clapperboard, FileText, Frame, Presentation, StickyNote, Table } from '../src/icons';

const picture = (color: string, paper = 'white') =>
  `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 160 90"><rect width="160" height="90" fill="${paper}"/><rect x="14" y="20" width="90" height="8" fill="${color}"/><rect x="14" y="38" width="60" height="4" fill="#8a8a8a"/></svg>`)}`;

const which = new URLSearchParams(location.search);
const has = (name: string) => which.has(name);

const NAMES = [
  'Faster claims',
  'Quarterly review',
  'Team offsite',
  'Pricing options',
  'Hiring plan',
  'Board update',
  'Launch checklist',
  'Customer interviews',
  'Budget',
];
const pathOf = (title: string, end = 'deck') =>
  `${title.toLowerCase().replaceAll(' ', '-')}.${end}`;
const all = (count: number): HomeFile[] => [
  ...NAMES.slice(0, count).map((title, i) => ({
    path: pathOf(title),
    title,
    about: `${i + 2} slides, changed ${i + 1} h ago`,
    href: `?open=${i}`,
    picture:
      has('cover') && i === 0
        ? 'cover.svg'
        : has('hangs') && i < 6
          ? `hangs-${i}.svg`
          : picture(i % 2 ? '#1d6b3f' : '#2b5a87'),
  })),
  ...(count > 1
    ? [
        {
          path: 'old-plan.deck',
          title: 'old-plan.deck',
          about: '',
          href: '?open=old',
          problem:
            'Part of it is damaged. Nothing in its files was changed, and the AI can repair it.',
          ask: 'Please mend the deck `old-plan.deck`.',
        },
      ]
    : []),
];

/** With `?claude` it can be asked from the page, and with `?asked` it was. */
const talks = has('claude') || has('asked');

const KINDS: FileKind[] = [
  { id: 'doc', one: 'document', many: 'documents', icon: <FileText />, make: true, holds: true },
  { id: 'deck', one: 'deck', many: 'decks', icon: <Presentation />, make: true, holds: true },
  {
    id: 'sheet',
    one: 'workbook',
    many: 'workbooks',
    icon: <Table />,
    make: true,
    ...(has('brings') && {
      brings: { one: 'an Excel file', endings: ['.xlsx', '.xlsm'], largest: 200 * 2 ** 20 },
    }),
  },
  { id: 'design', one: 'design', many: 'designs', icon: <Frame />, make: true },
  { id: 'board', one: 'board', many: 'boards', icon: <StickyNote />, make: true },
  // Its canvas has an older engine, at another address.
  { id: 'motion', one: 'clip', many: 'clips', icon: <Clapperboard /> },
];
const mixed = (): HomeFile[] => [
  { ...all(1)[0]!, kind: 'deck' },
  {
    kind: 'sheet',
    path: 'unit-costs.sheet',
    title: 'Unit costs',
    about: '3 sheets, changed 2 h ago',
    href: '?open=costs',
    picture: picture('#1d6b3f'),
  },
  {
    kind: 'doc',
    path: 'notes/pricing.md',
    title: 'Pricing memo',
    about: '640 words, changed 3 h ago',
    href: '?open=pricing',
    waiting: talks ? { suggestions: 2 } : undefined,
  },
  // One folder that holds a design and a board.
  {
    kind: 'design',
    path: 'launch',
    title: 'Sign-up screens',
    about: '4 artboards, changed yesterday',
    href: '?open=design',
    waiting: talks ? { suggestions: 1, answers: 1 } : undefined,
    picture: picture('#6b3fa0'),
  },
  {
    kind: 'board',
    path: 'launch',
    title: 'Launch week',
    about: '17 items, changed yesterday',
    href: '?open=board',
    picture: picture('#a35230'),
    darkPicture: picture('#e8a07c', '#24221f'),
  },
  {
    kind: 'motion',
    path: 'clips/how-it-works',
    title: 'how-it-works',
    about: '',
    ask: 'Please open the clip `clips/how-it-works`.',
  },
  {
    kind: 'doc',
    path: 'README.md',
    title: 'About this project',
    about: 'changed Dec 18',
    href: '?open=readme',
    aside: 'Other Markdown files',
  },
  {
    kind: 'doc',
    path: 'docs/setup.md',
    title: 'Setting it up',
    untitled: true,
    about: 'changed Dec 18',
    href: '?open=setup',
    aside: 'Other Markdown files',
  },
];
const thousands = (): HomeFile[] =>
  Array.from({ length: 5000 }, (_, i) => {
    const kind = KINDS[i % 5]!;
    return {
      kind: kind.id,
      path: `area-${i % 40}/file-${i}`,
      title: `${NAMES[i % NAMES.length]} ${i}`,
      about: `changed ${i} h ago`,
      href: `?open=${i}`,
      picture: picture('#2b5a87'),
    };
  });

/** One title as long as they can be. */
const long = 'A title that goes on '.repeat(9).trim();

/** With `?every` it has every kind, with `?many` 5,000 files of them, and with `?nothing` none. */
const several = has('every') || has('many') || has('nothing') || has('aside');

/** With `?bar`, the top of a canvas, with its way to all files. */
function Bar() {
  const href = useAllFiles();
  return (
    <TooltipProvider>
      <TitleField label="Deck" homeLabel="All files" homeHref={href} title="Plan" onRename={noop} />
    </TooltipProvider>
  );
}

/** With `?begun`, the page of a file that the AI was asked for a first version of. */
function Begun() {
  return (
    <TooltipProvider>
      <CanvasShell>
        <main id="dc-page">The plan</main>
      </CanvasShell>
    </TooltipProvider>
  );
}

/** With `?menu`, the command menu of a canvas, which finds the files of the project too. */
function Menu() {
  const [open, setOpen] = useState(true);
  const command = (id: string, title: string) => ({
    ...offer(id, title, () => (document.title = title)),
    group: 'Insert',
  });
  return (
    <TooltipProvider>
      <Button onClick={() => setOpen(true)}>Commands</Button>
      <CommandMenu
        commands={[command('chart', 'Insert a chart'), command('text', 'Insert text')]}
        files={projectFiles}
        otherwise={has('ask') ? (typed) => command('ask', `Ask AI: ${typed}`) : undefined}
        open={open}
        onOpenChange={setOpen}
      />
    </TooltipProvider>
  );
}

/** What uses the workbook, and the deck with `two`. Other files are used nowhere. */
const usage = async (path: string): Promise<Usage> => {
  await new Promise((done) => setTimeout(done, has('slow') ? 2000 : 20));
  if (has('blind')) throw new Error('Where it is used could not be read.');
  const unread = has('unread') ? [{ kind: 'motion', count: 2 }] : [];
  const deck = { kind: 'deck', path: 'faster-claims.deck', title: 'Faster claims' };
  const doc = { kind: 'doc', path: 'notes/pricing.md', title: 'Pricing memo' };
  if (has('two') && path === deck.path)
    return { used: [{ ...doc, places: [{ how: 'links', href: '?open=pricing' }] }], unread };
  if (path !== 'unit-costs.sheet') return { used: [], unread };
  return {
    used: [
      {
        ...deck,
        places: [
          { how: 'shows', where: 'slide 4', part: 'Costs by month', href: '?open=0&at=s4' },
          { how: 'shows', where: 'slide 7', part: 'Costs!B2:D9', href: '?open=0&at=s7' },
        ],
      },
      { ...doc, places: [{ how: 'links', where: 'What it costs', href: '?open=pricing&at=cost' }] },
    ],
    unread,
  };
};
const placing: Placing = {
  parts: async () => [
    { view: 'chart', title: 'Costs by month' },
    { view: 'Costs!A1:D12', title: 'Costs, the whole sheet' },
    { view: 'gone', title: 'An empty sheet' },
  ],
  look: async (_, view) =>
    view === 'gone'
      ? { problem: 'There is nothing on this sheet to show.' }
      : { picture: picture(view === 'chart' ? '#2b5a87' : '#1d6b3f') },
  place: async (_, view, into) => {
    if (into.path === 'notes/pricing.md') throw new Error('It was not placed: the disk is full.');
    location.assign(`?placed=${into.path}&view=${view}`);
  },
};

let deletions = 0;
let asked = 0;
const ASKED: Ask[] = [
  {
    id: 'a',
    text: 'Make a one-page summary of the pricing memo for the team.',
    state: 'waiting',
  },
  {
    id: 'b',
    text: 'Which of our decks still use last year’s numbers?',
    state: 'answered',
    answer: 'Two of them do: “Quarterly review” and “Spring plan”. I can update both if you want.',
  },
  {
    id: 'c',
    text: 'Shorten the third slide.',
    file: { kind: 'deck', path: 'quarterly.deck', title: 'Quarterly review' },
    state: 'away',
  },
  { id: 'd', text: 'Sort the workbook by region.', state: 'left' },
  { id: 'e', text: 'Add a chart of costs.', state: 'seen', there: true },
  { id: 'f', text: 'Translate the memo.', state: 'stopped' },
];
const noop = () => {};
if (has('begun')) begun.keep({ id: 'a', kind: 'deck', path: 'plan.deck' });

/** The page of all files, with `?none` or `?few` of them. */
function Page() {
  const [files, setFiles] = useState(() =>
    has('none') || has('nothing')
      ? has('readme')
        ? [
            ...mixed().filter((f) => f.aside),
            ...(has('many') ? thousands().slice(0, 300) : []),
          ].map(({ href: _, ...f }) => ({
            ...f,
            ask: `Please open the document \`${f.path}\`.`,
            aside: 'Other Markdown files, which need doc-canvas',
            unmade: true,
          }))
        : []
      : has('aside')
        ? [
            ...mixed().filter((f) => f.aside),
            ...(has('damaged')
              ? [
                  {
                    ...all(2).at(-1)!,
                    kind: 'doc',
                    path: 'notes/old.md',
                    aside: 'Other Markdown files',
                  },
                ]
              : []),
            ...(has('many')
              ? thousands().map((f) => ({ ...f, aside: 'Other Markdown files' }))
              : []),
          ]
        : has('many')
          ? thousands()
          : has('every')
            ? [
                ...mixed(),
                ...(has('long') ? [{ ...mixed()[1]!, path: 'long.sheet', title: long }] : []),
              ]
            : all(has('few') ? 3 : NAMES.length),
  );
  const [deleted, setDeleted] = useState<(DeletedFile & { file: HomeFile })[]>(() =>
    has('every')
      ? [
          {
            id: 'old',
            kind: 'deck',
            path: 'spring.deck',
            title: 'Spring plan',
            when: '2 days ago',
            uncommitted: true,
            file: { ...all(1)[0]!, kind: 'deck', path: 'spring.deck', title: 'Spring plan' },
          },
        ]
      : [],
  );
  // The AI makes a file at any moment.
  useEffect(() => {
    const made = () => setFiles((all) => [...all, ...mixed().slice(0, 1)]);
    const again = () => setFiles((all) => [...all, mixed().find((f) => f.kind === 'board')!]);
    const renamed = () =>
      setFiles((all) => all.map((f) => (f.kind === 'board' ? { ...f, title: 'By AI' } : f)));
    addEventListener('renamed', renamed);
    addEventListener('made', made);
    addEventListener('again', again);
    return () => {
      removeEventListener('renamed', renamed);
      removeEventListener('made', made);
      removeEventListener('again', again);
    };
  }, []);
  const [asks, setAsks] = useState<Ask[]>(() => (has('asked') ? ASKED : []));
  // The AI hears of it, and answers, at any moment.
  useEffect(() => {
    const heard = (e: Event) => {
      const how = (e as CustomEvent<Partial<Ask>>).detail;
      setAsks((all) => all.map((a, i) => (i ? a : { ...a, ...how })));
    };
    addEventListener('heard', heard);
    return () => removeEventListener('heard', heard);
  }, []);
  const asking: Asking = {
    asks,
    onAsk: async (text, file, from) => {
      if (text === 'Bad') throw new Error('It was not sent: the canvas has stopped.');
      if (text === 'Slow') await new Promise((done) => setTimeout(done, 1000));
      setAsks((all) => [{ id: String(asked++), text, file, ...from, state: 'waiting' }, ...all]);
    },
    onAgain: async ({ id }) =>
      setAsks((all) => all.map((a) => (a.id === id ? { ...a, state: 'waiting' } : a))),
    onForget: async ({ id }) => setAsks((all) => all.filter((a) => a.id !== id)),
    onTakeBack: async ({ id }) => {
      if (has('given')) return true;
      setAsks((all) => all.filter((a) => a.id !== id));
      return false;
    },
  };
  const same = (a: HomeFile, b: HomeFile) => a.path === b.path && a.kind === b.kind;
  const back = async (id: string, file: HomeFile) => {
    // Its place was taken by another meanwhile.
    const path = has('taken') ? `${file.path}-2` : file.path;
    setDeleted((all) => all.filter((d) => d.id !== id));
    setFiles((all) => [{ ...file, path }, ...all]);
    return path;
  };
  return (
    <TooltipProvider>
      <FilesHome
        {...(several
          ? { words: { one: 'file', many: 'files' }, title: 'All files', kinds: KINDS, deleted }
          : { words: { one: 'deck', many: 'decks' } })}
        files={files}
        asking={talks ? asking : undefined}
        fromFiles={
          has('gives')
            ? {
                onStart: async (title, kind, given, say) => {
                  say('Storing “Brief.pdf”…');
                  await new Promise((done) => setTimeout(done, 200));
                  if (title === 'Bad')
                    throw new Halfway(
                      '“Bad” was made, but the AI was not asked. “Brief.pdf” was not stored: the disk is full. Try again to go on with the same deck.',
                      '?halfway',
                    );
                  const names = given.files.map((f) => f.path ?? f.name);
                  location.hash = JSON.stringify([title, kind, names, given.text, given.keep]);
                },
                onNamed: async (words) => {
                  await new Promise((done) => setTimeout(done, 20));
                  const files = [
                    { path: 'notes/pricing.md', kind: 'document' },
                    { path: 'data/prices.xlsx' },
                  ].filter((f) => f.path.includes(words.toLowerCase()));
                  return { files, cut: words === 'deep' };
                },
              }
            : undefined
        }
        onNew={async (title, kind) => {
          if (title === 'Slow') await new Promise((done) => setTimeout(done, 500));
          if (title === 'Bad' || title === 'Slow')
            throw new Error('No deck was made: the folder is full.');
          const file = { path: 'new', title, about: 'changed just now', href: '?new' };
          setFiles((all) => [{ ...file, kind: kind || undefined }, ...all]);
        }}
        onBring={async (file) => {
          await new Promise((done) => setTimeout(done, 200));
          if (file.name.startsWith('Bad')) throw new Error(`“${file.name}” is not an Excel file.`);
          location.hash = `brought=${file.name}`;
        }}
        onRename={async (file, title) => {
          await new Promise((done) => setTimeout(done, 100));
          setFiles((all) => all.map((f) => (same(f, file) ? { ...f, title } : f)));
        }}
        onCopy={async (file) => {
          const copy = { ...file, path: `copy-${file.path}`, title: `${file.title} copy` };
          setFiles((all) => [copy, ...all]);
          return copy.path;
        }}
        // Only the plan for hiring speaks of interviews in its text.
        onSearch={async (words) => ('interviews'.includes(words) ? ['hiring-plan.deck'] : [])}
        onDelete={async (file) => {
          // It waits for a tab that has the file open.
          if (has('slow')) await new Promise((done) => setTimeout(done, 1500));
          const { kind, path, title } = file;
          const id = String(deletions++);
          setFiles((all) => all.filter((f) => !same(f, file)));
          setDeleted((all) => [{ id, kind, path, title, when: 'just now', file }, ...all]);
          return { id, back: () => back(id, file) };
        }}
        {...(has('links') && { onUsed: ({ path }) => usage(path), placing })}
        onPutBack={async ({ id }) => back(id, deleted.find((d) => d.id === id)!.file)}
      />
    </TooltipProvider>
  );
}

createRoot(document.getElementById('root')!).render(
  has('begun') ? <Begun /> : has('bar') ? <Bar /> : has('menu') ? <Menu /> : <Page />,
);
