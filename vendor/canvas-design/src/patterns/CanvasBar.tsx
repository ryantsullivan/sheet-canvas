import { AI, AI_COMMANDS, THE_AI, THE_AI_FIRST } from '../ai';
import { useEffect, useRef, type ReactNode } from 'react';
import { offer, type Command } from '../commands';
import { Button, IconButton, Tooltip } from '../components/Button';
import { CommandDropdown } from '../components/CommandDropdown';
import type { MenuEntry } from '../components/CommandItems';
import { MenuLabel, MenuRadioGroup, MenuRadioItem, MenuSeparator } from '../components/Menu';
import { useFolds } from '../components/folds';
import {
  ChevronDown,
  Command as CommandIcon,
  Download,
  Keyboard,
  MessageSquare,
  Monitor,
  Moon,
  MoreHorizontal,
  Play,
  Plus,
  Redo2,
  Sparkles,
  Sun,
  Undo2,
} from '../icons';
import { setTheme, useTheme, type ThemeChoice } from '../theme';
import { ConnectionPill, TopBarShell, type ConnectionState } from './chrome';

/**
 * The keys for what Claude suggests, the same in every canvas. They work while words are typed and in a cell,
 * where a bare bracket or Control with Enter means something else.
 */
export const REVIEW_KEYS = {
  open: 'Mod-Alt-R',
  next: 'Mod-Alt-.',
  previous: 'Mod-Alt-,',
  accept: 'Mod-Alt-Enter',
  reject: 'Mod-Alt-Backspace',
} as const;

/** How Claude's changes land. */
export type ClaudeMode = 'auto' | 'suggest' | 'direct';
const MODES: [ClaudeMode, string][] = [
  ['auto', 'Auto'],
  ['suggest', 'Always suggest'],
  ['direct', 'Edit directly'],
];

/** Where the file stands. */
export type ReviewState = 'draft' | 'in-review' | 'approved';
const STATES: [ReviewState, string][] = [
  ['draft', 'Draft'],
  ['in-review', 'In review'],
  ['approved', 'Approved'],
];
export const reviewStateName = (state: ReviewState) => STATES.find(([id]) => id === state)![1];

export interface BarClaude {
  /** Asks about what is selected, or about the file. */
  ask?: Command;
  /** More ways to talk with Claude, such as the chat. */
  more?: Command[];
  /** Takes back Claude's last change, and puts it back where the canvas can. */
  undo: Command;
  redo?: Command;
  /** How Claude's changes land in this file, and what each way does here. */
  mode?: {
    value: ClaudeMode;
    says: Record<ClaudeMode, string>;
    disabled?: boolean;
    onChange: (mode: ClaudeMode) => void;
  };
  /** Whether what is asked reaches Claude at once. Left out while that is not known. */
  hears?: { listening: boolean; title?: string; detail?: string };
}

export interface BarReview {
  /** How many suggestions and comments are open. */
  suggestions: number;
  comments: number;
  /** Claude answered, and nobody has read it yet. */
  news?: boolean;
  /** Whether the panel with them shows, and its id while it does. Left out where they always show. */
  open?: boolean;
  panel?: string;
  /** Opens and closes them, or goes to the first where they are always beside the content. */
  toggle: Command;
  /** Going through them and settling them, then what else belongs to a review. */
  groups: MenuEntry[][];
  state?: { value: ReviewState; disabled?: boolean; onChange: (state: ReviewState) => void };
}

export interface CanvasBarProps {
  /** The way to all files and the title: `TitleField`. */
  title: ReactNode;
  /** What can be put in, or a menu of the canvas's own with a `BarInsert` as its button. */
  insert?: { groups: MenuEntry[][]; disabled?: boolean } | ReactNode;
  undo: Command;
  redo: Command;
  /** The one place that belongs to this canvas alone, and what it does as entries for a narrow bar. */
  own?: { show: ReactNode; entries: MenuEntry[][] };
  claude: BarClaude;
  review: BarReview;
  /** How the canvas is shown. The theme, the command menu and the keys are added to it. */
  view: MenuEntry[][];
  /** Called as the View menu opens, for a canvas that reads again what is in it. */
  viewOpens?: () => void;
  commandMenu: Command;
  shortcuts: Command;
  /** Ways to present, the usual one first. */
  present?: Command[];
  exports: {
    groups: MenuEntry[][];
    disabled?: boolean;
    /** Such as "Exporting, 40%". */ doing?: string;
  };
  saved: {
    state: ConnectionState;
    word: string;
    /** The longest word it changes to. */ room?: string;
  };
}

const icon = (Icon: typeof Undo2) => <Icon size={16} aria-hidden="true" />;
const some = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;

/** The choice of a theme, for the View menu and the command menu. */
export function useThemeCommands(): Command[] {
  const { choice } = useTheme();
  const one = (id: ThemeChoice, title: string, Icon: typeof Sun): Command => ({
    id: `theme.${id}`,
    title,
    group: 'View',
    keys: '',
    icon: icon(Icon),
    checked: choice === id,
    keywords: ['theme', 'light', 'dark', 'appearance', 'night'],
    enabled: true,
    run: () => setTheme(id),
  });
  return [
    one('system', 'Theme: as the system', Monitor),
    one('light', 'Theme: light', Sun),
    one('dark', 'Theme: dark', Moon),
  ];
}

/** The Insert button, for a canvas whose menu shows more than commands. */
export function BarInsert({ disabled, ...rest }: { disabled?: boolean }) {
  return (
    <Button size="sm" variant="ghost" aria-label="Insert" disabled={disabled} {...rest}>
      {icon(Plus)}
      <span className="dc-bar-word">Insert</span>
      <ChevronDown size={12} aria-hidden="true" />
    </Button>
  );
}

/** A button in the place that is the canvas's own. `panel` is the id of what it opens and closes. */
export function BarOwn({ command, panel }: { command: Command; panel?: string }) {
  const on = command.checked;
  return (
    <Tooltip content={command.title} shortcut={command.keys}>
      <Button
        size="sm"
        variant="ghost"
        aria-label={command.title}
        {...(panel
          ? { 'aria-expanded': !!on, 'aria-controls': on ? panel : undefined }
          : { 'aria-pressed': on })}
        disabled={!command.enabled}
        onClick={command.run}
      >
        {command.icon}
        <span className="dc-bar-word">{command.title}</span>
      </Button>
    </Tooltip>
  );
}

/** Stands in a menu, to say that it opened. */
function Opened({ then }: { then: () => void }) {
  const latest = useRef(then);
  latest.current = then;
  useEffect(() => latest.current(), []);
  return null;
}

function Step({
  command,
  name,
  children,
}: {
  command: Command;
  name: string;
  children: ReactNode;
}) {
  return (
    <IconButton
      size="sm"
      label={name}
      shortcut={command.keys}
      disabled={!command.enabled}
      onClick={command.run}
    >
      {children}
    </IconButton>
  );
}

/** Asking Claude, what it did last, how its changes land, and whether it is listening. */
function ClaudeMenu({ claude }: { claude: BarClaude }) {
  const { ask, more = [], undo, redo, mode, hears } = claude;
  const deaf = hears?.listening === false;
  const title =
    hears?.title ??
    (deaf ? `${THE_AI_FIRST} is not listening now` : `${THE_AI_FIRST} is listening`);
  const detail =
    hears?.detail ??
    (deaf
      ? 'What you ask is kept. Send Claude Code any message, and it reads this first.'
      : 'What you ask reaches it at once.');
  return (
    <CommandDropdown
      label={AI}
      tip={
        deaf ? title : `${AI_COMMANDS.ask}, undo its last change, and choose how its changes land`
      }
      groups={[ask ? [ask, ...more] : more, redo ? [undo, redo] : [undo]]}
      after={() => (
        <>
          {mode && (
            <>
              <MenuSeparator />
              <MenuLabel>How {THE_AI}’s changes land</MenuLabel>
              <MenuRadioGroup
                value={mode.value}
                onValueChange={(to) => !mode.disabled && mode.onChange(to as ClaudeMode)}
              >
                {MODES.map(([id, name]) => (
                  <MenuRadioItem key={id} value={id}>
                    <span className="dc-menu-option">
                      <span>{name}</span>
                      <span className="dc-menu-detail">{mode.says[id]}</span>
                    </span>
                  </MenuRadioItem>
                ))}
              </MenuRadioGroup>
            </>
          )}
          {hears && (
            <div className="dc-bar-hears" data-deaf={deaf || undefined}>
              <strong>{title}</strong>
              <span>{detail}</span>
            </div>
          )}
        </>
      )}
      trigger={
        <Button
          size="sm"
          variant="ghost"
          className="dc-bar-claude"
          data-deaf={deaf || undefined}
          aria-label={deaf ? `${AI}, not listening` : AI}
        >
          {icon(Sparkles)}
          <span className="dc-bar-word">{AI}</span>
          <ChevronDown size={12} aria-hidden="true" />
        </Button>
      }
    />
  );
}

/** The way to the suggestions and comments, how many are open, and going through them. */
function ReviewButton({ review }: { review: BarReview }) {
  const { suggestions, comments, news, open, panel, toggle, groups, state } = review;
  const count = suggestions + comments;
  const waits = [
    suggestions > 0 && some(suggestions, 'suggestion'),
    comments > 0 && some(comments, 'comment'),
    news && 'a new answer',
  ].filter((one): one is string => !!one);
  const words = waits.length > 2 ? `${waits[0]}, ${waits[1]} and ${waits[2]}` : waits.join(' and ');
  return (
    <span className="dc-bar-pair" data-news={news || undefined}>
      <Tooltip
        content={words ? `Review: ${words}` : 'Suggestions and comments'}
        shortcut={toggle.keys}
      >
        <Button
          size="sm"
          variant="ghost"
          aria-label={words ? `Review${count ? ` ${count}` : ''}: ${words}` : 'Review'}
          aria-expanded={open}
          aria-controls={open ? panel : undefined}
          disabled={!toggle.enabled}
          onClick={toggle.run}
        >
          {icon(MessageSquare)}
          <span className="dc-bar-word">Review</span>
          {count > 0 && (
            <>
              {' '}
              <span className="dc-panel-toggle-count">{count}</span>
            </>
          )}
        </Button>
      </Tooltip>
      <CommandDropdown
        label="More for the review"
        tip="More for the review"
        groups={groups}
        after={
          state &&
          (() => (
            <>
              <MenuSeparator />
              <MenuLabel>Where it stands</MenuLabel>
              <MenuRadioGroup
                value={state.value}
                onValueChange={(to) => !state.disabled && state.onChange(to as ReviewState)}
              >
                {STATES.map(([id, name]) => (
                  <MenuRadioItem key={id} value={id}>
                    {name}
                  </MenuRadioItem>
                ))}
              </MenuRadioGroup>
            </>
          ))
        }
        trigger={
          <Button
            size="sm"
            variant="ghost"
            className="dc-bar-more"
            aria-label="More for the review"
          >
            <ChevronDown size={12} aria-hidden="true" />
          </Button>
        }
      />
    </span>
  );
}

/** What the file is for: a press does the usual, and the menu beside it has the other ways. */
function Present({ ways }: { ways: Command[] }) {
  const first = ways[0]!;
  const label = 'More ways to present';
  return (
    <span className="dc-split">
      <Tooltip content={first.title} shortcut={first.keys}>
        <Button size="sm" aria-label="Present" disabled={!first.enabled} onClick={first.run}>
          <Play size={14} aria-hidden="true" />
          <span className="dc-bar-word">Present</span>
        </Button>
      </Tooltip>
      {ways.length > 1 && (
        <CommandDropdown
          label={label}
          tip={label}
          groups={[ways]}
          disabled={!first.enabled}
          trigger={
            <Button
              size="sm"
              className="dc-split-more"
              aria-label={label}
              disabled={!first.enabled}
            >
              <ChevronDown size={14} aria-hidden="true" />
            </Button>
          }
        />
      )}
    </span>
  );
}

/**
 * The top bar of every canvas. Each control has one place, one look and one name, so a canvas gives what they
 * do and not how they are drawn. As it narrows, the words leave the buttons first, then the canvas's own views
 * and redo go into the View menu, which is called More then.
 */
export function CanvasBar({
  title,
  insert,
  undo,
  redo,
  own,
  claude,
  review,
  view,
  viewOpens,
  commandMenu,
  shortcuts,
  present,
  exports,
  saved,
}: CanvasBarProps) {
  const at = useRef<HTMLSpanElement>(null);
  const folds = useFolds(at);
  const folded = folds.includes('views');
  const noExport = folds.includes('export');
  const themes = useThemeCommands();
  const state = review.state?.value ?? 'draft';
  const menus = insert && typeof insert === 'object' && 'groups' in insert ? insert : null;
  const views: MenuEntry[][] = [
    ...(folded ? [[{ ...redo, icon: icon(Redo2) }], ...(own?.entries ?? [])] : []),
    ...(noExport
      ? [
          ...review.groups,
          [
            {
              id: 'bar.export',
              title: 'Export',
              icon: icon(Download),
              within: exports.groups as Command[][],
            },
          ],
        ]
      : []),
    ...view,
    [
      {
        id: 'bar.theme',
        title: 'Theme',
        icon: icon(Sun),
        within: [
          themes.map((c) => {
            const name = c.title.replace('Theme: ', '');
            return { ...c, title: name[0]!.toUpperCase() + name.slice(1) };
          }),
        ],
      },
    ],
    [
      { ...commandMenu, icon: icon(CommandIcon) },
      { ...shortcuts, icon: icon(Keyboard) },
    ],
  ];
  return (
    <TopBarShell
      start={
        <div className="dc-bar-start">
          {title}
          {state !== 'draft' && (
            <span className="dc-bar-state" data-state={state}>
              {reviewStateName(state)}
            </span>
          )}
        </div>
      }
      actions={
        <>
          <span ref={at} hidden />
          {menus ? (
            <CommandDropdown
              label="Insert"
              groups={menus.groups}
              disabled={menus.disabled}
              trigger={<BarInsert disabled={menus.disabled} />}
            />
          ) : (
            (insert as ReactNode)
          )}
          <span className="dc-bar-pair">
            <Step command={undo} name="Undo">
              {icon(Undo2)}
            </Step>
            <span className="dc-bar-views">
              <Step command={redo} name="Redo">
                {icon(Redo2)}
              </Step>
            </span>
          </span>
          {own && <span className="dc-bar-own dc-bar-views">{own.show}</span>}
          <ClaudeMenu claude={claude} />
          <ReviewButton review={review} />
          <CommandDropdown
            key={String(folded)}
            label={folded ? 'More' : 'View'}
            tip={folded ? 'More' : 'View'}
            groups={views}
            after={viewOpens && (() => <Opened then={viewOpens} />)}
            trigger={
              <Button size="sm" variant="ghost" aria-label={folded ? 'More' : 'View'}>
                {icon(folded ? MoreHorizontal : Monitor)}
                <span className="dc-bar-views">
                  <ChevronDown size={12} aria-hidden="true" />
                </span>
              </Button>
            }
          />
          {present?.[0] && <Present ways={present} />}
          <span className="dc-bar-export">
            <CommandDropdown
              label="Export"
              groups={exports.groups}
              disabled={exports.disabled}
              trigger={
                <Button
                  size="sm"
                  variant="ghost"
                  aria-label={exports.doing ?? 'Export'}
                  disabled={exports.disabled}
                >
                  {icon(Download)}
                  <span className="dc-bar-word">{exports.doing ?? 'Export'}</span>
                  <ChevronDown size={12} aria-hidden="true" />
                </Button>
              }
            />
          </span>
          <Tooltip content={saved.word}>
            <span className="dc-bar-saved">
              <ConnectionPill state={saved.state} room={saved.room}>
                <span className="dc-bar-saved-word">{saved.word}</span>
                {/* A narrow bar shows a dot, but it says in words that the work is not in the file. */}
                <span className="dc-bar-saved-short" data-word={saved.word.split(',')[0]} />
              </ConnectionPill>
            </span>
          </Tooltip>
        </>
      }
    />
  );
}

/** Commands for going through suggestions, with the shared names and keys. */
export function reviewCommands(does: {
  enabled: boolean;
  next: () => void;
  previous: () => void;
  accept?: () => void;
  reject?: () => void;
  /** Whether there is one to settle now, where that differs. */
  canAccept?: boolean;
  canReject?: boolean;
  /** Keys that a canvas had before, which go on working. */
  also?: Partial<Record<'next' | 'previous' | 'accept' | 'reject', string[]>>;
}): Command[] {
  const { enabled, canAccept = enabled, canReject = enabled, also = {} } = does;
  const one = (
    id: 'next' | 'previous' | 'accept' | 'reject',
    title: string,
    can: boolean,
    run: (() => void) | undefined,
  ): Command[] =>
    run
      ? [
          {
            ...offer(`suggestion.${id}`, title, run, { enabled: can }),
            group: 'Review',
            keys: REVIEW_KEYS[id],
            ...(also[id] && { alsoKeys: also[id] }),
            keywords: ['suggestion', 'review', 'ai', 'claude'],
          },
        ]
      : [];
  return [
    ...one('next', 'Next suggestion', enabled, does.next),
    ...one('previous', 'Previous suggestion', enabled, does.previous),
    ...one('accept', 'Accept the suggestion', canAccept, does.accept),
    ...one('reject', 'Reject the suggestion', canReject, does.reject),
  ];
}
