import { AI_COMMANDS, THE_AI } from '../ai';
import {
  memo,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from 'react';
import { offer, pressesKeys, type Command } from '../commands';
import { Button, IconButton } from '../components/Button';
import { CommandDropdown } from '../components/CommandDropdown';
import { ContextMenu, browserMenu } from '../components/ContextMenu';
import {
  Copy,
  ExternalLink,
  FileInput,
  FileText,
  Link,
  MoreHorizontal,
  PencilLine,
  Sparkles,
  Trash2,
  TriangleAlert,
} from '../icons';
import { capital, keyOf, type FileAct, type HomeFile } from './homeFiles';
import { turns } from './turns';

/** What a card can ask of the page. It stays the same, so that a card is drawn again only when its file changes. */
export interface CardActs {
  open: (file: HomeFile, newTab?: boolean) => void;
  /** A press on the link of the file, before the browser follows it. */
  follow: (e: MouseEvent, file: HomeFile) => void;
  rename: (file: HomeFile) => void;
  /** The new title, or null for none, and whether a key ended it. */
  named: (file: HomeFile, title: string | null, byKey: boolean) => void;
  copy: (file: HomeFile) => void;
  /** Takes what to say to Claude about the file, or sends it where the page can. */
  ask: (file: HomeFile) => void;
  /** Asks what the person wants of Claude about the file. */
  askAbout: (file: HomeFile) => void;
  /** A press on a file that cannot be opened from here. */
  tell: (file: HomeFile) => void;
  remove: (file: HomeFile) => void;
  /** Say which files use it. */
  used: (file: HomeFile) => void;
  /** Place a live block of it in another file. */
  place: (file: HomeFile) => void;
}

/** What the page can do: to files, and `used` to say where one is used. */
export type PageAct = FileAct | 'used';

interface CardProps {
  file: HomeFile;
  /** The word for a file of its kind. */
  one: string;
  icon?: ReactNode;
  /** Whether all of its picture shows. */
  whole?: boolean;
  /** Whether to say what kind it is. */
  kinds: boolean;
  /** What the page can do, of which a file can leave some out. */
  can: readonly PageAct[];
  naming: boolean;
  /** It is being deleted, which waits for a canvas that has it open. */
  going: boolean;
  /** Whether the page can send a request to Claude. */
  asks: boolean;
  /** Another number once the files can be reached again, when pictures that did not come get another try. */
  round: number;
  acts: CardActs;
}

/** What the button and the menu call a request about a file that cannot be opened from here. */
const askWords = (opens: boolean, asks: boolean) =>
  opens
    ? `${AI_COMMANDS.ask} to open`
    : asks
      ? `${AI_COMMANDS.ask} to repair it`
      : `Copy a message for ${THE_AI}`;

/** What can be done with a file, with its key while its card has the keys. */
export function commandsOf({
  file,
  can,
  asks,
  acts,
}: Pick<CardProps, 'file' | 'can' | 'asks' | 'acts'>): Command[][] {
  const { href, problem } = file;
  const opens = !!href && !problem;
  const may = (act: FileAct) => can.includes(act) && (!file.can || file.can.includes(act));
  const keyed = (keys: string, command: Command) => ({ ...command, keys });
  const groups: Command[][] = [[], [], [], []];
  if (opens)
    groups[0]!.push(
      keyed(
        'Enter',
        offer('open', 'Open', () => acts.open(file), {
          icon: <FileText size={16} aria-hidden="true" />,
        }),
      ),
      offer('tab', 'Open in a new tab', () => acts.open(file, true), {
        icon: <ExternalLink size={16} aria-hidden="true" />,
      }),
    );
  if (file.ask)
    groups[0]!.push(
      offer('ask', askWords(!problem, asks), () => acts.ask(file), {
        icon: asks ? (
          <Sparkles size={16} aria-hidden="true" className="dc-clay" />
        ) : (
          <Copy size={16} aria-hidden="true" />
        ),
      }),
    );
  if (!problem && may('rename'))
    groups[1]!.push(
      keyed(
        'F2',
        offer('rename', 'Rename', () => acts.rename(file), {
          icon: <PencilLine size={16} aria-hidden="true" />,
        }),
      ),
    );
  if (!problem && may('copy'))
    groups[1]!.push(
      keyed(
        'Mod-D',
        offer('copy', 'Duplicate', () => acts.copy(file), {
          icon: <Copy size={16} aria-hidden="true" />,
        }),
      ),
    );
  if (can.includes('used'))
    groups[2]!.push(
      offer('used', 'Used in…', () => acts.used(file), {
        icon: <Link size={16} aria-hidden="true" />,
      }),
    );
  if (opens && may('place'))
    groups[2]!.push(
      offer('place', 'Place in another file…', () => acts.place(file), {
        icon: <FileInput size={16} aria-hidden="true" />,
      }),
    );
  // As in the menus of what is on a canvas, just before what deletes it.
  if (asks && opens)
    groups[3]!.push(
      offer('about', AI_COMMANDS.ask, () => acts.askAbout(file), {
        icon: <Sparkles size={16} aria-hidden="true" className="dc-clay" />,
      }),
    );
  if (may('delete'))
    groups[3]!.push(
      keyed(
        'Delete',
        offer('delete', 'Delete', () => acts.remove(file), {
          icon: <Trash2 size={16} aria-hidden="true" />,
        }),
      ),
    );
  return groups;
}

/** The keys of a card or a row, for what can be done with its file. */
const keysOf = (commands: Command[]) => (e: KeyboardEvent<HTMLElement>) => {
  // One in the open menu is not for the card.
  if (!e.currentTarget.contains(e.target as Node)) return;
  const command = commands.find((c) => c.keys !== 'Enter' && pressesKeys(e.nativeEvent, c.keys));
  if (!command) return;
  // The browser has some of these keys for itself. A key held down is one press.
  e.preventDefault();
  if (!e.repeat) command.run();
};

/** The button for the menu of a file. */
function More({ name, groups }: { name: string; groups: Command[][] }) {
  return (
    <span className="dc-file-more">
      <CommandDropdown
        groups={groups}
        trigger={
          <IconButton label={`More for ${name}`} size="sm">
            <MoreHorizontal size={16} aria-hidden="true" />
          </IconButton>
        }
      />
    </span>
  );
}

/** The words of a file, or a press on them that opens it. */
function Opens({
  file,
  acts,
  label,
  children,
}: {
  file: HomeFile;
  acts: CardActs;
  label?: string;
  children: ReactNode;
}) {
  if (file.problem || !file.href)
    return (
      // The button beside it does it with the keys.
      <div
        className="dc-file-open"
        tabIndex={-1}
        onClick={file.problem ? undefined : () => acts.tell(file)}
      >
        {children}
      </div>
    );
  return (
    <a
      className="dc-file-open"
      href={file.href}
      aria-label={label}
      onClick={(e) => acts.follow(e, file)}
    >
      {children}
    </a>
  );
}

const Damaged = () => <TriangleAlert className="dc-file-damaged" aria-hidden="true" />;

/** Whether two answers of the page say the same of a file, however often it is asked. */
const same = (a: HomeFile, b: HomeFile) => a === b || JSON.stringify(a) === JSON.stringify(b);

function sameProps<P extends { file: HomeFile }>(a: P, b: P) {
  const keys = Object.keys(a) as (keyof P)[];
  return keys.every((k) => k === 'file' || a[k] === b[k]) && same(a.file, b.file);
}

export const FileCard = memo(function FileCard(props: CardProps) {
  const { file, one, icon, whole, kinds, naming, going, asks, round, acts } = props;
  const { title, path, problem } = file;
  const groups = commandsOf(props);
  const commands = groups.flat();
  const name = title || path;
  const about = [kinds && capital(one), file.about].filter(Boolean).join(', ');
  return (
    <li data-file={keyOf(file)}>
      <ContextMenu label={name} groups={groups} disabled={commands.length === 0}>
        <div
          className="dc-file"
          aria-busy={going || undefined}
          onKeyDown={naming ? undefined : keysOf(commands)}
        >
          <Opens file={file} acts={acts} label={`${name}, ${about}`}>
            <Picture file={file} icon={icon} round={round} whole={whole} />
            {!naming && <strong>{problem ? path : name}</strong>}
          </Opens>
          {naming && (
            <TitleInput
              title={title}
              label={`Title of the ${one}`}
              onDone={(title, byKey) => acts.named(file, title, byKey)}
            />
          )}
          <span className="dc-file-about">
            {problem ? `This ${one} cannot be opened. ${problem}` : about}
          </span>
          {!problem && <span className="dc-file-path">{path}</span>}
          {file.ask && (
            <CopyForClaude
              text={file.ask}
              word={one}
              opens={!problem}
              onAsk={asks ? () => acts.ask(file) : undefined}
            />
          )}
          {commands.length > 0 && <More name={name} groups={groups} />}
        </div>
      </ContextMenu>
    </li>
  );
}, sameProps);

/** A file that is out of the way, by its name in a list. It has the keys and the menu that a card has. */
export const FileRow = memo(function FileRow(props: Omit<CardProps, 'kinds' | 'round'>) {
  const { file, one, icon, naming, going, asks, acts } = props;
  const { title, path, problem } = file;
  const groups = commandsOf(props);
  const commands = groups.flat();
  const name = title || path;
  return (
    <li data-file={keyOf(file)}>
      <ContextMenu label={name} groups={groups} disabled={commands.length === 0}>
        <div
          className="dc-file-row"
          aria-busy={going || undefined}
          onKeyDown={naming ? undefined : keysOf(commands)}
        >
          {problem ? <Damaged /> : icon}
          {naming ? (
            <TitleInput
              title={title}
              label={`Title of the ${one}`}
              onDone={(title, byKey) => acts.named(file, title, byKey)}
            />
          ) : (
            <Opens file={file} acts={acts}>
              <strong>{problem ? path : name}</strong>
              {problem ? (
                <span>{`This ${one} cannot be opened. ${problem}`}</span>
              ) : (
                <span className="dc-file-path">{path}</span>
              )}
            </Opens>
          )}
          {file.ask && (
            <CopyForClaude
              text={file.ask}
              word={one}
              opens={!problem}
              onAsk={asks ? () => acts.ask(file) : undefined}
            />
          )}
          {commands.length > 0 && <More name={name} groups={groups} />}
        </div>
      </ContextMenu>
    </li>
  );
}, sameProps);

/** The name of a file above what a search found inside it. It too has the keys and the menu of a card. */
export const FileHead = memo(function FileHead(props: Omit<CardProps, 'kinds' | 'round'>) {
  const { file, one, icon, naming, going, acts } = props;
  const { title, path } = file;
  const groups = commandsOf(props);
  const commands = groups.flat();
  const name = title || path;
  return (
    <ContextMenu label={name} groups={groups} disabled={commands.length === 0}>
      <h3
        data-file={keyOf(file)}
        aria-busy={going || undefined}
        onKeyDown={naming ? undefined : keysOf(commands)}
      >
        {icon}
        {naming ? (
          <TitleInput
            title={title}
            label={`Title of the ${one}`}
            onDone={(title, byKey) => acts.named(file, title, byKey)}
          />
        ) : (
          <Opens file={file} acts={acts}>
            <span>{name}</span>
            <span className="dc-file-path">{path}</span>
          </Opens>
        )}
        {commands.length > 0 && <More name={name} groups={groups} />}
      </h3>
    </ContextMenu>
  );
}, sameProps);

/** How long until a picture that did not come is asked for again, which doubles each time. */
const RETRY = 15_000;
/** After this many it is not asked for again until the file changes or the page has been away. */
const TRIES = 5;
/** One that takes longer is given up for now, so that a canvas that hangs does not hold up the others. */
const PATIENCE = 10_000;
/** A browser asks for six things at once. Pictures leave room for the list and for a new file. */
const take = turns(3);

const DARK = '(prefers-color-scheme: dark)';
const isDark = () => {
  const { theme } = document.documentElement.dataset;
  return theme ? theme === 'dark' : matchMedia(DARK).matches;
};
const onTheme = (heard: () => void) => {
  const scheme = matchMedia(DARK);
  const root = new MutationObserver(heard);
  root.observe(document.documentElement, { attributeFilter: ['data-theme'] });
  scheme.addEventListener('change', heard);
  return () => {
    root.disconnect();
    scheme.removeEventListener('change', heard);
  };
};

/** The picture of a file, that of its kind while there is none, or a warning where it cannot be read. */
function Picture({
  file,
  icon,
  round,
  whole,
}: {
  file: HomeFile;
  icon?: ReactNode;
  round: number;
  whole?: boolean;
}) {
  const dark = useSyncExternalStore(onTheme, isDark);
  const src = file.problem ? undefined : (dark && file.darkPicture) || file.picture;
  const [drawn, setDrawn] = useState<string | null>(null);
  // The last picture stays until the next one is there.
  const shown = src && drawn;
  return (
    <span className="dc-file-picture" data-whole={whole || undefined}>
      {file.problem ? <Damaged /> : shown ? <img src={shown} alt="" draggable={false} /> : icon}
      {src && src !== drawn && (
        <Fetched
          key={`${src} ${round}`}
          src={src}
          onDrawn={() => setDrawn(src)}
          onGone={() => setDrawn(null)}
        />
      )}
    </span>
  );
}

/** The picture at `src`, asked for once it is near and has its turn, and again if it does not come. */
function Fetched({
  src,
  onDrawn,
  onGone,
}: {
  src: string;
  onDrawn: () => void;
  onGone: () => void;
}) {
  const [turn, setTurn] = useState(0);
  const place = useRef<HTMLSpanElement>(null);
  const end = useRef(() => {});
  const image = useRef<HTMLImageElement>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  /** Not while it waits for another try. */
  const [asking, setAsking] = useState(true);
  useEffect(() => {
    const watch = new IntersectionObserver(
      (seen) => {
        if (!seen.some((one) => one.isIntersecting)) return;
        watch.disconnect();
        end.current = take(() => setTurn(1));
      },
      { rootMargin: '300px' },
    );
    watch.observe(place.current!);
    return () => {
      watch.disconnect();
      clearTimeout(timer.current);
      end.current();
    };
  }, []);
  const gone = () => {
    clearTimeout(timer.current);
    // Taking it off the page alone would leave the request open.
    image.current?.removeAttribute('src');
    end.current();
    setAsking(false);
    onGone();
    if (turn >= TRIES) return;
    const again = () => {
      end.current = take(() => {
        setTurn(turn + 1);
        setAsking(true);
      });
    };
    timer.current = setTimeout(again, RETRY * 2 ** (turn - 1));
  };
  const latest = useRef(gone);
  latest.current = gone;
  useEffect(() => {
    if (turn > 0 && asking) timer.current = setTimeout(() => latest.current(), PATIENCE);
  }, [turn, asking]);
  return (
    <span ref={place} className="dc-file-fetched">
      {turn > 0 && asking && (
        <img
          key={turn}
          ref={image}
          src={src}
          alt=""
          onLoad={() => {
            clearTimeout(timer.current);
            end.current();
            onDrawn();
          }}
          onError={gone}
        />
      )}
    </span>
  );
}

function TitleInput({
  title,
  label,
  onDone,
}: {
  title: string;
  label: string;
  onDone: (title: string | null, byKey: boolean) => void;
}) {
  const field = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  useLayoutEffect(() => field.current!.select(), []);
  const finish = (keep: boolean, byKey: boolean) => {
    if (done.current) return;
    done.current = true;
    onDone(keep ? field.current!.value.trim() || null : null, byKey);
  };
  return (
    <input
      ref={field}
      className="dc-field dc-file-title"
      aria-label={label}
      defaultValue={title}
      maxLength={200}
      autoFocus
      {...browserMenu}
      onBlur={() => finish(true, false)}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === 'Enter' || e.key === 'Escape') {
          e.preventDefault();
          finish(e.key === 'Enter', true);
        }
      }}
    />
  );
}

/** Takes what to say to Claude, to paste where the person talks with it. */
export function CopyForClaude({
  text,
  word,
  opens = false,
  onAsk,
}: {
  text: string;
  word: string;
  /** Claude is asked to open the file, and not to repair it. */
  opens?: boolean;
  /** Sends it to Claude, where the page can. */
  onAsk?: () => void;
}) {
  const [copied, setCopied] = useState<boolean | null>(null);
  return (
    <span className="dc-copy-for-claude">
      <Button
        size="sm"
        onClick={() => {
          if (onAsk) return onAsk();
          void navigator.clipboard.writeText(text).then(
            () => setCopied(true),
            () => setCopied(false),
          );
        }}
      >
        {onAsk ? <Sparkles size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
        {askWords(opens, !!onAsk)}
      </Button>
      <span role="status">
        {copied === true && 'Copied. Paste it in Claude Code.'}
        {copied === false &&
          `It could not be copied. Ask ${THE_AI} to ${opens ? 'open' : 'repair'} this ${word}.`}
      </span>
    </span>
  );
}
