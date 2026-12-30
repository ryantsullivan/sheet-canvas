import {
  useCallback,
  useEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
} from 'react';
import {
  AI,
  AI_COMMANDS,
  BarOwn,
  CanvasBar,
  CanvasShell,
  ClaudeStatus,
  ConnectionNotice,
  ConnectionNoticeSlot,
  ExportCard,
  PageMenu,
  REVIEW_KEYS,
  reviewCommands,
  StatusBarShell,
  StatusGroup,
  THE_AI_FIRST,
  TitleField,
  TooltipProvider,
  offer,
  pressesKeys,
  takePlace,
  useAllFiles,
  useExport,
  useThemeCommands,
  type Command,
  type ConnectionState,
} from '@canvas/design';
import {
  ChartColumn,
  ICON_SIZE,
  Info,
  MessageSquare,
  Presentation,
  Redo2,
  Command as CommandIcon,
  Search,
  Sigma,
  Sparkles,
  Table,
  TriangleAlert,
  Undo2,
  Workflow,
} from '@canvas/design/icons';
import {
  ChartCard,
  Dashboard,
  nameOf,
  type Asked,
  type ChartSource,
  type TileView,
} from '@sheet-canvas/dashboard';
import {
  contains,
  FormulaBar,
  Grid,
  GridController,
  isOneCell,
  linksOf,
  useGridState,
  useSheetVersion,
  rangeName,
  type Cell,
  type ChartKind,
  type Float,
  type GridHandle,
  type Range,
} from '@sheet-canvas/grid';
import { useBusy } from './busy';
import { panelOverlay } from './cellsPanel';
import { ChartPanel } from './ChartPanel';
import { Beginning, LeftBehind } from './Beginning';
import { Ask } from './Ask';
import { CellCard, type CellCardHandle } from './CellCard';
import { CitedText } from './CitedText';
import { commandKey, Commands, type Shown } from './Commands';
import { checkOverlay } from './check';
import { CheckPanel } from './CheckPanel';
import { claudeOverlay } from './claude';
import type { ErrorFrom, Step } from './explain';
import { ExplainPanel } from './ExplainPanel';
import { FindBar, foundOverlay, type FindBarHandle, type Replacing } from './FindBar';
import { FormatBar, formatCommands } from './FormatBar';
import { CHARTS, InsertMenu, SPARKS, type SparkKind } from './InsertMenu';
import {
  addressOf,
  inSheet,
  linkTo,
  referenceTo,
  opens,
  placeIn,
  placeOf,
  useLink,
  viewed,
} from './links';
import { LimitsPanel } from './LimitsPanel';
import { HoverCard, type Pointer } from './review/HoverCard';
import { commentAt, hitAt, reviewOverlays, suggestedAt, type Active } from './review/overlays';
import { ReviewPanel, type Draft } from './review/ReviewPanel';
import type { On, Pick } from './review/source';
import { firstPlace, many } from './review/words';
import { RulesPanel } from './RulesPanel';
import { WhatIfPanel } from './scenarios/WhatIfPanel';
import { saveCsv } from './csv';
import { copyName, freeId, freeName, nearest } from './sheets';
import { HeaderMenu } from './HeaderMenu';
import { commandsOf, menuOf, type Entry } from './menuItems';
import { SheetMenu, sheetCommands, sizeEntries } from './SheetMenu';
import { PrintedSheet } from './PrintedSheet';
import { NamesPanel } from './NamesPanel';
import { TablesPanel } from './TablesPanel';
import { Tabs } from './Tabs';
import { overAt, typedOverlay, useTypedOver, type TypedOver } from './typedOver';
import { useCheck } from './useCheck';
import { useWalk } from './useWalk';
import { useWordsKept } from './useWordsKept';
import { Unopened } from './Unopened';
import { NO_WALKS, isOnBoard, litWords, walkOverlay, type Walk, type WalkStop } from './walk';
import { WalkCard, type WalkHandle } from './WalkCard';
import { writeCells } from './clipboard';
import { KeeperContext } from './words';
import type { ClaudeAtWork, SheetInfo, SheetsEdit, WorkbookSource } from './workbook';

const WORDS = {
  connected: 'Saved',
  saving: 'Saving',
  connecting: 'Connecting',
  offline: 'Offline',
  typing: 'Not saved',
};
/** What each way does that Claude's changes can land. */
const MODES = {
  auto: `${THE_AI_FIRST} fills new sheets directly. On sheets that have content, it suggests.`,
  suggest: 'Every change waits for you to accept or reject it.',
  direct: `${THE_AI_FIRST} changes the workbook at once. You can still undo each change.`,
};
const PANEL = 'sc-sheet';
const SCENARIOS = 'sc-scenarios';
const CHECK = 'sc-check';
/** The panels beside the sheet, with what outlined cells are told to be in. */
const BESIDE = {
  floats: 'in the chart',
  rules: 'in the conditional format',
  limits: 'in the validation',
  tables: 'in the table',
  names: 'in the name',
};
type Beside = keyof typeof BESIDE;
const REVIEW = 'sc-review';
/** What a new name can be. The engine also turns down what reads as a cell. */
const IS_NAME = /^[\p{L}_][\p{L}\d._]*$/u;
/** Narrower than this, the review panel covers the sheet, so it only opens when asked. */
const WIDE = 1000;
/** What Claude does for lack of a button: the command, what it asks, and other words for it. */
const CHORES: [string, string, string[]][] = [
  [`${AI_COMMANDS.ask} to remove duplicates`, 'Remove the rows that are there more than once.', ['duplicate', 'unique', 'dedupe']], // prettier-ignore
  [`${AI_COMMANDS.ask} to split a column`, 'Split this column into several, at each comma or space.', ['text to columns', 'separate']], // prettier-ignore
];

/** One open workbook: its sheets, the grid, and where Claude is in it. */
export function Page({ workbook }: { workbook: WorkbookSource }) {
  const state = useSyncExternalStore(
    useCallback((listener: () => void) => workbook.subscribe(listener), [workbook]),
    () => workbook.getState(),
  );
  const { sheets, claude, connection, ready, look } = state;
  const readOnly = !ready || !!state.stopped;
  const [left, setLeft] = useState(() => workbook.leftBehind?.read() ?? []);
  const [wanted, setWanted] = useState<string | null>(null);
  const [said, setSaid] = useState('');
  const doing = useBusy();
  // Why the page did not go where it was asked to, for a while.
  const [away, setAway] = useState<string | null>(null);
  /** What was done, where that is not to be seen in the sheet. */
  const [news, setNews] = useState<string | null>(null);
  useEffect(() => {
    if (!away && !news) return;
    const timer = setTimeout(() => (setAway(null), setNews(null)), 10_000);
    return () => clearTimeout(timer);
  }, [away, news]);
  const before = useRef<readonly SheetInfo[]>([]);
  const open = nearest(sheets, wanted, before.current);
  const id = open?.id;
  useEffect(() => {
    before.current = sheets;
    // A sheet that went away stays away from here: coming back does not take the person to it.
    if (id && id !== wanted) setWanted(id);
  }, [sheets, id, wanted]);

  // One controller for each sheet, so its selection is still there when the person comes back.
  const controllers = useMemo(() => new Map<string, GridController>(), [workbook]); // eslint-disable-line react-hooks/exhaustive-deps
  const controllerOf = useCallback(
    (id: string) => {
      let controller = controllers.get(id);
      const sheet = workbook.sheet(id);
      if (controller?.sheet !== sheet)
        controllers.set(id, (controller = new GridController(sheet)));
      return controller!;
    },
    [controllers, workbook],
  );
  const grid = useMemo(() => (id ? controllerOf(id) : null), [controllerOf, id]);
  // The sheet whose formula is being typed while another one shows, to point at its cells.
  const [asking, setAsking] = useState<{ id: string; grid: GridController } | null>(null);
  const typing = asking?.grid ?? grid;
  useEffect(() => {
    grid?.setReadOnly(readOnly);
    asking?.grid.setReadOnly(readOnly);
  }, [grid, asking, readOnly]);

  // The dashboards that show their cells instead. A formula that points at one needs its cells too.
  const [asCells, setAsCells] = useState<ReadonlySet<string>>(new Set());
  const [known, setKnown] = useState(sheets);
  if (known !== sheets) {
    setKnown(sheets);
    // Claude made a dashboard of the sheet that the person is typing in.
    const plain = known.some((s) => s.id === id && !s.dashboard);
    if (id && plain && open.dashboard && typing?.state.edit)
      setAsCells((was) => new Set([...was, id]));
  }
  const board =
    id && open.dashboard && !asking && !asCells.has(id) ? workbook.dashboard?.(id) : undefined;
  const showCells = (of: string, cells = true) =>
    setAsCells((was) => new Set(cells ? [...was, of] : [...was].filter((id) => id !== of)));
  const [link, linkUsed] = useLink();
  useEffect(() => {
    if (!link || !ready) return;
    // What is typed in a cell is taken first, or keeps the person where they are.
    if (typing && !typing.commit({ focus: false })) return linkUsed();
    const to = sheets.find((s) => s.id === link.sheet);
    if (!to?.dashboard || to.hidden) {
      const is = !to ? 'gone' : to.hidden ? 'hidden' : 'not a dashboard any more';
      setAway(`The sheet that the link opens is ${is}.`);
      linkUsed();
      return;
    }
    setWanted(to.id);
    setAsCells((was) => new Set([...was].filter((id) => id !== to.id)));
  }, [link, ready]); // eslint-disable-line react-hooks/exhaustive-deps
  const seen = useRef<typeof link>(null);
  useEffect(() => {
    // Whoever left before the tile was there does not go to it on coming back.
    if (link && board && link.sheet === id) seen.current = link;
    else if (link && link === seen.current) linkUsed();
  }, [link, board, id, linkUsed]);
  // A new object each time, so that Claude hears of coming back to the same tile too.
  const [inTile, setInTile] = useState<{ tile: TileView | null }>({ tile: null });
  useEffect(() => () => setInTile({ tile: null }), [board]);

  const handle = useRef<GridHandle>(null);
  const panel = useRef<HTMLDivElement>(null);
  const focusSheet = () => (handle.current ? handle.current.focus() : panel.current?.focus());
  // The cells on screen now, for what is still to come when others may be.
  const onScreen = useRef<GridController | null>(null);
  useEffect(() => {
    onScreen.current = board ? null : grid;
  });
  const type = useRef(false);
  useEffect(() => {
    if (type.current) focusSheet();
    type.current = false;
  });
  // Whoever opens a workbook can type at once, unless they are already somewhere on the page.
  const arrived = useRef(false);
  useEffect(() => {
    if (arrived.current || !handle.current) return;
    arrived.current = true;
    if (document.activeElement === document.body) handle.current.focus();
  });

  useEffect(() => {
    if (!asking || !grid) return;
    asking.grid.visit(grid);
    // The formula is done, or given up: back to its sheet.
    const settle = () => {
      if (asking.grid.state.edit) return;
      asking.grid.visit();
      setAsking(null);
      type.current = true;
      // Its sheet may be gone; then the one that shows stays.
      const { sheets } = workbook.getState();
      if (sheets.some((s) => s.id === asking.id && !s.hidden)) setWanted(asking.id);
    };
    settle();
    return asking.grid.subscribe(settle);
  }, [workbook, asking, grid]);
  const lost = !!asking && !sheets.some((s) => s.id === asking.id && !s.hidden);
  useEffect(() => {
    if (lost) asking?.grid.cancelEdit();
  }, [lost, asking]);

  /** Opens a sheet, unless something typed in the open one cannot be taken now. */
  const show = (to: string, focus: boolean): boolean => {
    if (typing?.canVisit && id) {
      if (to === id) {
        typing.takeFocus();
        return true;
      }
      setAsking(asking ?? { id, grid: typing });
      setWanted(to);
      return true;
    }
    if (typing && !typing.commit({ focus: false })) return false;
    if (to !== id) {
      type.current = focus;
      setWanted(to);
    } else if (focus) focusSheet();
    return true;
  };
  /** A cell being typed in is taken first: its sheet may be about to go. */
  const edit = (change: SheetsEdit): boolean => {
    if (readOnly || !typing?.commit({ focus: false })) return false;
    return workbook.apply(change) !== false;
  };

  const printing = useRef<Range | null>(null);
  const print = (range: Range | null) => {
    if (typing && !typing.commit({ focus: false })) return;
    printing.current = range;
    // After the menu it was chosen from has gone.
    setTimeout(() => window.print());
  };

  const addSheet = () => {
    const [id, name] = [freeId(sheets), freeName(sheets)];
    if (!edit({ type: 'add', id, name, at: sheets.findIndex((s) => s.id === open?.id) + 1 }))
      return;
    show(id, true);
    setSaid(`${name} added.`);
  };
  const duplicate = (from: string) => {
    const [id, name] = [freeId(sheets), copyName(sheets.find((s) => s.id === from)!.name, sheets)];
    if (!edit({ type: 'duplicate', from, id, name })) return;
    show(id, true);
    setSaid(`${name} added.`);
  };
  /** How often the command menu asked for another name for the open sheet. */
  const [renames, setRenames] = useState(0);
  const allFiles = useAllFiles();
  const themes = useThemeCommands();
  const saved = useSaved(typing, connection);
  // What was just put on the sheet, which gets the keyboard.
  const inserted = useRef<string | null>(null);
  const addChart = (kind: ChartKind) => {
    inserted.current = null;
    if (!grid?.commit({ focus: false })) return;
    const { ranges } = grid.state.selection;
    const before = new Set(grid.sheet.floats?.().map(({ id }) => id));
    grid.apply([{ type: 'chart', range: ranges[0]!, more: ranges.slice(1), kind }]);
    const made = grid.sheet.floats?.().find(({ id }) => !before.has(id));
    // The page says why when there is none.
    inserted.current = made?.id ?? null;
    if (made) setSaid(`${made.label} added.`);
  };
  const addSparks = (kind: SparkKind) => {
    if (!grid?.commit({ focus: false })) return;
    grid.apply([{ type: 'sparks', range: grid.state.selection.ranges[0]!, kind }]);
    // The page says why when there are none.
    if (!grid.refused) setSaid('Sparklines added beside the cells.');
  };
  const toChart = () => {
    const { current } = inserted;
    if (!current || !handle.current?.focusFloat(current)) focusSheet();
  };

  const act = (way: 'undo' | 'redo') => {
    if (readOnly || typing?.state.edit) return;
    // Undoing may move the cells that were copied, so their outline goes, as it does in the grid.
    typing?.dropCopied();
    // What was said about the change has gone with it.
    setAway(null);
    setNews(null);
    turnTo(workbook[way]());
    setSaid(way === 'undo' ? 'Undone.' : 'Done again.');
  };
  /** What changed is never out of sight. */
  const turnTo = (sheet?: string | null) => {
    if (workbook.getState().sheets.some((s) => s.id === sheet && !s.hidden)) setWanted(sheet!);
  };
  const undoClaude = () => {
    if (readOnly || (typing && !typing.commit({ focus: false }))) return;
    typing?.dropCopied();
    const done = state.canUndoClaude ? workbook.undoClaude?.() : null;
    if (!done) return setSaid(`${THE_AI_FIRST} has made no change that can be undone.`);
    turnTo(done.sheet);
    // With the last one its button goes, and the focus would too.
    if (!workbook.getState().canUndoClaude) type.current = true;
    // What was left as it is says so itself.
    setSaid(done.left === 'none' ? `${THE_AI_FIRST}’s last change is undone.` : '');
  };

  /** After a click the keys are the sheet's again. Who presses a button by its key may press it once more. */
  const clicked = (e: { detail: number }, act: () => void) => {
    act();
    if (!e.detail) return;
    // What is being typed keeps the keys, wherever it is typed.
    if (typing?.state.edit) typing.takeFocus();
    else focusSheet();
  };

  const last = useRef({ id, board });
  useEffect(() => {
    // The open sheet went away with the focus in it, or shows in the other way now.
    const { current: was } = last;
    const other = was.id !== id || was.board !== board;
    if (was.id && other && !asking && document.activeElement === document.body) focusSheet();
    last.current = { id, board };
  }, [id, board, asking]);

  const reachable = sheets.some((s) => s.id === claude?.sheet && !s.hidden);
  const place = useRef<ClaudeAtWork | null>(null);
  useEffect(() => {
    // Asked to show where Claude is, on a sheet that was not open yet.
    const { current } = place;
    if (current?.range && current.sheet === id)
      handle.current?.scrollTo({ row: current.range.top, col: current.range.left });
    place.current = null;
  }, [id, board]);
  /** Scrolls to cells, on whatever sheet they are. False when they cannot be shown now. */
  const reveal = (at: ClaudeAtWork & { sheet: string }): boolean => {
    if (at.sheet === id && !board) {
      if (at.range) handle.current?.scrollTo({ row: at.range.top, col: at.range.left });
      return true;
    }
    if (at.sheet !== id && !show(at.sheet, false)) return false;
    if (at.range && sheets.some((s) => s.id === at.sheet && s.dashboard)) showCells(at.sheet);
    place.current = at;
    return true;
  };
  const showClaude = () => {
    if (claude?.sheet && reachable) reveal({ ...claude, sheet: claude.sheet });
  };
  // A search on the page of all files, or a link in another file, opens the workbook at some cells.
  const [sought] = useState(takePlace);
  const isThere = useRef(false);
  useEffect(() => {
    if (!sought || !ready || (!grid && !board) || isThere.current) return;
    isThere.current = true;
    const to = viewed(sought, sheets, (id) => workbook.sheet(id), state.names);
    const sheet = sheets.find((s) => s.id === to?.sheet);
    if (!to || !sheet)
      return setAway(`The link goes to ${sought}, which is not in this workbook any more.`);
    if (to.range) showRange(inSheet(sheet.name, rangeName(to.range)));
    // The link to a tile is followed as the ones that the page gives itself.
    else if (to.tile) location.hash = new URL(linkTo(sheet.id, to.tile)).hash;
    else if (sheet.hidden) setAway(`${sheet.name} is hidden. The sheet options show it again.`);
    else show(sheet.id, true);
  }, [sought, ready, grid, board]); // eslint-disable-line react-hooks/exhaustive-deps
  /** Selects cells and shows them. False when they cannot be shown now. */
  const showRange = (text: string): boolean => {
    setAway(null);
    setNews(null);
    const at = placeOf(text, sheets);
    if (!at) return false;
    const sheet = sheets.find((s) => s.id === at.sheet);
    // The one that is hidden stays so, since that is for a person to change.
    if (sheet?.hidden) {
      setAway(`Those cells are on a sheet that is hidden: ${text}.`);
      return false;
    }
    // What is being typed is taken first, or keeps the person where they are.
    if (typing && !typing.commit({ focus: false })) return false;
    if (!reveal(at)) return false;
    if (asking) {
      // Taking a formula that pointed at another sheet goes back to its own, and to its tiles.
      setWanted(at.sheet);
      if (sheet?.dashboard) showCells(at.sheet);
    }
    controllerOf(at.sheet).selectRange(at.range);
    // The page only draws again when it goes to another sheet or from tiles to cells.
    // The cell takes the keys once it is drawn. The field of the one before is about to go.
    if (at.sheet === id && !board && !asking) grid?.takeFocus();
    else type.current = true;
    return true;
  };

  /** Goes to what the name box found nowhere on its own sheet: Plan!B4, a name, or a sheet. */
  const goElsewhere = (text: string): string | null => {
    const lower = text.toLowerCase();
    const named = () => {
      for (const { id } of sheets) {
        const range = workbook.sheet(id).resolveName?.(text);
        if (range) return { sheet: id, range };
      }
      return null;
    };
    const at = placeOf(text, sheets) ?? named();
    const sheet = sheets.find((s) => (at ? s.id === at.sheet : s.name.toLowerCase() === lower));
    if (!sheet) {
      // As in Excel, a new name is for the selected cells.
      if (!grid || board || asking || readOnly || !state.names || !IS_NAME.test(text))
        return 'There is no cell, name or sheet like this in the workbook.';
      const place = referenceTo(open!.name, rangeName(grid.state.selection.ranges.at(-1)!));
      if (edit({ type: 'name', name: text, to: place })) {
        setNews(`${text} is the name of ${place} now. Formulas on every sheet can use it.`);
        focusSheet();
      }
      return null;
    }
    if (sheet.hidden) return `${sheet.name} is hidden. The sheet options show it again.`;
    // Where it cannot go, such as from half a formula, the page has said why.
    if (at) showRange(inSheet(sheet.name, rangeName(at.range)));
    else show(sheet.id, true);
    return null;
  };

  useWordsKept(workbook.words, state, typing, asking?.id ?? id);

  // The panel beside the sheet that is about the whole workbook.
  const [side, setSide] = useState<'scenarios' | 'review' | 'check' | null>(null);
  // Whether the review panel went out of sight while a comment was being written there.
  const [keeping, setKeeping] = useState(false);
  const { words } = workbook;
  const [draft, showDraft] = useState<Draft | null>(null);
  // Counts the times that words were put in it, which its field takes up when it is made anew.
  const [filled, setFilled] = useState(0);
  const setDraft = (to: Draft | null) => {
    showDraft(to);
    words?.set('draft', to ?? undefined);
    if (!to) words?.write('new', '');
  };
  const leaveReview = () => {
    const fields = document.querySelectorAll<HTMLTextAreaElement>(`#${REVIEW} textarea`);
    const written = [...fields].some((field) => field.value.trim());
    setKeeping(written);
    if (!written) setDraft(null);
  };

  // What the panel beside the sheet explains, and the way there. Empty while it is closed.
  const [trail, setTrail] = useState<readonly Step[]>([]);
  const requests = useRef(0);
  const { explainer } = workbook;
  const explain = (step: Step) => {
    if (typing?.commit({ focus: false }) !== false) {
      setTrail([step]);
    }
  };
  /** Opens where a cell leads. False when it leads nowhere. */
  const follow = ({ row, col }: Cell, to?: string): boolean => {
    const view = grid?.sheet.cell(row, col);
    const link = to ?? view?.link ?? linksOf(view)[0];
    if (!link || !open) return false;
    const place = placeIn(link);
    if (place === null) window.open(link, '_blank', 'noopener,noreferrer');
    else {
      const whole = place.includes('!') ? place : inSheet(open.name, place);
      if (placeOf(whole, sheets)) showRange(whole);
      else setAway(`The link goes to ${place}, which is not in this workbook any more.`);
    }
    return true;
  };
  const [sizing, setSizing] = useState<'row' | 'col' | null>(null);
  /** The cell that gets a link, or the words that are selected in the text that is typed. */
  const [linking, setLinking] = useState<Cell | 'words' | null>(null);
  const linkedNow =
    linking === 'words'
      ? typing?.wordsLook?.own.link
      : linking && grid?.sheet.cell(linking.row, linking.col)?.ownLink;
  const askLink = () => {
    if (typing?.canLinkWords) return setLinking('words');
    // What is typed for the whole cell counts, so it goes into it first.
    if (grid && !asking && grid.commit({ focus: false })) setLinking(grid.state.selection.active);
  };
  const leadTo = (typed: string) => {
    if (!grid || !linking) return;
    if (linking === 'words') return typing?.linkWords(typed);
    const { row, col } = linking;
    const { selection, merges } = grid.state;
    // An empty cell says where it leads. A quote at the start would be taken for Excel's mark of a text.
    const words = typed.replace(/^#/, '').replace(/^'/, "''");
    // The card of a cell shows under the pointer too, whatever is selected.
    const isPicked = selection.ranges.some((range) => contains(range, row, col));
    if (!grid.sheet.input(row, col))
      grid.apply([{ type: 'set', cells: [{ row, col, input: words }] }, { type: 'look', ranges: [merges.area(linking)], link: typed }]); // prettier-ignore
    else if (isPicked) grid.dress({ link: typed });
    else grid.apply([{ type: 'look', ranges: [merges.area(linking)], link: typed }]);
    setSaid('Linked.');
  };
  const cellCard = useRef<CellCardHandle>(null);
  /** Puts a misspelled name right, unless the formula has changed since it was explained. */
  const fix = ({ address, formula, fix }: ErrorFrom) => {
    const at = placeOf(address, sheets);
    if (!at || !fix?.instead || typing?.commit({ focus: false }) === false) return;
    const { top: row, left: col } = at.range;
    const sheet = workbook.sheet(at.sheet);
    if (sheet.input(row, col) !== formula) return;
    const cells = [{ row, col, input: fix.instead.formula }];
    sheet.apply([{ type: 'set', cells }]);
    setSaid(`Changed to ${fix.instead.name}.`);
  };
  const allTypedOver = useTypedOver(explainer, workbook.sheet);
  const typedOver = useMemo(
    () => allTypedOver.filter((one) => one.sheet === id),
    [allTypedOver, id],
  );
  const putBack = ({ row, col }: TypedOver) => {
    if (!grid) return;
    // Read again, as rows may have moved since the card opened.
    const now = explainer?.typedOver().filter((one) => one.sheet === id) ?? [];
    const over = overAt(now, grid.sheet, row, col);
    if (!over) return;
    grid.apply([{ type: 'set', cells: [{ row, col, input: over.formula }] }]);
    setSaid('The formula is back.');
  };
  // The person may order a table while its figures are listed.
  const followAsked = useCallback(
    (asked: Asked) =>
      setTrail((trail) => {
        const [from, ...rest] = trail;
        return from && 'tile' in from && from.sheet === id && from.asked !== asked
          ? [{ ...from, asked }, ...rest]
          : trail;
      }),
    [id],
  );
  const closeExplain = () => {
    setTrail([]);
    uncover();
    // Back to the tile that was explained, or the sheet.
    const [from] = trail;
    const tile =
      from && 'tile' in from && from.sheet === id
        ? panel.current?.querySelector<HTMLElement>(`[data-tile="${CSS.escape(from.tile)}"]`)
        : null;
    if (tile) tile.focus();
    else focusSheet();
  };

  // Finding text, on the open sheet or on all that show.
  const [finding, setFinding] = useState<'find' | 'replace' | null>(null);
  const [found, setFound] = useState<readonly Cell[]>([]);
  const finder = useRef<FindBarHandle>(null);
  const find = (replacing: boolean) => {
    if (asking || !grid?.commit({ focus: false })) return;
    setFinding(replacing || finding === 'replace' ? 'replace' : 'find');
    finder.current?.focus();
  };

  const shown = sheets.filter((s) => !s.hidden).map((s) => s.id).join('\n'); // prettier-ignore
  const findable = useMemo(
    () => shown.split('\n').map((id) => ({ id, sheet: workbook.sheet(id) })),
    [shown, workbook],
  );
  const goToFound = (sheet: string, cell: Cell) => {
    // A formula that points at cells here keeps the page where it is.
    if (asking || !show(sheet, false)) return;
    if (sheets.some((s) => s.id === sheet && s.dashboard)) showCells(sheet);
    controllerOf(sheet).selectCell(cell);
    setSaid(`On ${sheets.find((s) => s.id === sheet)?.name}.`);
  };
  const replaceFound = (changes: Replacing[]): boolean => {
    if (readOnly || asking || !grid) return false;
    grid.dropCopied();
    workbook.applyTogether(
      changes.map(({ sheet, cells }) => ({ sheet, edits: [{ type: 'set', cells }] })),
    );
    return true;
  };

  // The panel beside the sheet, and the cells of what is open in it.
  const [beside, setBeside] = useState<Beside | null>(null);
  const [charting, setCharting] = useState<string | null>(null);
  const asked = useRef(false);
  const [marked, setMarked] = useState<readonly Range[]>([]);
  // One panel shows at a time. The others stay as they were behind it, until it closes.
  const [latest, setLatest] = useState<'side' | 'beside'>('side');
  const charted = !board && beside === 'floats' && grid?.sheet.floats?.().find((f) => f.id === charting); // prettier-ignore
  const besideNow = beside === 'floats' && !(charted && charted.chart) ? null : beside;
  const cells = !board && grid && besideNow && grid.sheet[besideNow] ? besideNow : null;
  const front = trail.length ? 'explain' : cells && (latest === 'beside' || !side) ? cells : side;
  const check = useCheck((side === 'check' && workbook.checker) || null, front === 'check');
  /** After a panel closes. Where the next one would cover the sheet again, it closes too. */
  const uncover = () => {
    if (innerWidth >= WIDE) return;
    leaveReview();
    setSide(null);
    setBeside(null);
  };
  const closeBeside = () => {
    // The chart is still what the keys are about. In a cell, Delete would empty that instead.
    const chart = beside === 'floats' ? charting : null;
    setBeside(null);
    uncover();
    if (!chart || !handle.current?.focusFloat(chart)) handle.current?.focus();
  };
  const tool = (which: Beside) =>
    grid?.sheet[which] && {
      open: front === which,
      toggle: () => {
        if (front === which) return closeBeside();
        asked.current = true;
        setBeside(which);
        setLatest('beside');
        setTrail([]);
      },
    };
  const rules = tool('rules');
  const limits = tool('limits');
  const tables = tool('tables');
  const names = state.names && tool('names');

  const openReview = () => {
    setSide('review');
    setLatest('side');
    setTrail([]);
  };
  const openSide = (which: 'scenarios' | 'check') => {
    if (side !== which) leaveReview();
    // One that is there already takes the focus by itself only as it is made.
    else raised.current = which === 'check' ? CHECK : SCENARIOS;
    setSide(which);
    setLatest('side');
    setTrail([]);
  };
  // What was typed when the page closed the last time.
  const reopened = useRef(false);
  const reopen = useEffectEvent(() => {
    if (!ready || !words || reopened.current) return;
    const cell = words.get('cell');
    if (cell && sheets.some((s) => s.id === cell.sheet && !s.hidden)) {
      if (cell.sheet !== id) return setWanted(cell.sheet);
      if (board) return showCells(cell.sheet);
      if (!grid) return;
      grid.selectCell(cell);
      grid.startEdit({ text: cell.text, mode: 'edit' });
      setSaid('What you were typing is here again.');
    }
    reopened.current = true;
    words.set('cell', undefined);
    const draft = words.get('draft');
    if (!draft) return;
    if (!words.written('new')) return setDraft(null);
    showDraft(draft);
    openReview();
  });
  useEffect(() => reopen(), [ready, id, board, grid]);
  const raised = useRef<string | null>(null);
  useEffect(() => {
    const to = raised.current && document.getElementById(raised.current);
    // Of all that waits for the person, the one that they asked for.
    const card = raised.current === REVIEW && to ? to.querySelector<HTMLElement>('.dc-thread[data-active]') : null; // prettier-ignore
    if (to) (card ?? to).focus({ preventScroll: true });
    raised.current = null;
  });
  const closeSide = () => {
    setSide(null);
    uncover();
    focusSheet();
  };

  // Suggestions and comments.
  const { review } = state;
  const source = workbook.review;
  const reviewing = front === 'review';
  const [active, setActive] = useState<Active>(null);
  const pointer = useRef<Pointer>({});
  const waiting = review ? review.suggestions.length : 0;
  const talking = review ? review.threads.filter((t) => !t.resolved).length : 0;
  const opened = useRef(false);
  useEffect(() => {
    // Suggestions that wait when the workbook opens show at once, unless they would cover the sheet. A
    // later one only counts at the button, since the cells must not move while someone works in them.
    if (opened.current || !state.ready || !review) return;
    opened.current = true;
    if (!review.suggestions.length || innerWidth < WIDE || front) return;
    setSide('review');
    setLatest('side');
  }, [review?.suggestions, state.ready]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    // The card of what the person selects is the active one.
    if (!grid || !id || !review || board) return;
    let last = grid.state.selection.active;
    return grid.subscribe(() => {
      const { row, col } = grid.state.selection.active;
      // Much else happens on a grid that is no choice of the person's.
      if (row === last.row && col === last.col) return;
      last = { row, col };
      const hit = hitAt(review, id, row, col);
      if (hit) setActive((was) => (was?.id === hit.id ? was : hit));
    });
  }, [grid, id, board, review]);
  const showOn = (at: On) => {
    if (sheets.find((s) => s.id === at.sheet)?.hidden)
      return setAway('Those cells are on a sheet that is hidden.');
    reveal(at);
  };
  /** Starts a comment on what the person is at: a tile, the dashboard, or the selected cells. */
  const comment = (toClaude: boolean) => {
    if (board) {
      commentOnTile(toClaude, inTile.tile);
      return false;
    }
    if (!source || !grid || !id || readOnly || !typing?.commit({ focus: false })) return false;
    const { ranges } = grid.state.selection;
    const { rows, cols } = grid.state;
    const names = ranges.map((range) => rangeName(range, rows.count, cols.count));
    const on = source.pin(ranges.map((range) => ({ sheet: id, range })));
    if (!on) return false;
    setDraft({ toClaude, on, where: `${open!.name}!${names.join(', ')}` }); // prettier-ignore
    openReview();
    return true;
  };
  /** Starts one with its words there already, to be changed or sent. */
  const askFor = (ask: string) => {
    const { words } = workbook;
    const typed = words?.written('new').trim() ?? '';
    if (!comment(true)) return;
    // What was typed and not sent yet stays, above it.
    if (!typed.includes(ask)) words?.write('new', typed ? `${typed}\n\n${ask}` : ask);
    setFilled((n) => n + 1);
  };
  /** Starts one on something that is not cells, such as a chart. It is on the cells behind it. */
  const commentAbout = (toClaude: boolean, about: string, cells: On | null) => {
    if (!source || readOnly || !typing?.commit({ focus: false })) return;
    const on = cells ? source.pin([cells]) : [];
    if (!on) return;
    setDraft({ toClaude, on, about, where: about.charAt(0).toUpperCase() + about.slice(1) });
    openReview();
  };
  const commentOnTile = (toClaude: boolean, tile: TileView | null) => {
    const from = tile?.cells[0] && placeOf(tile.cells[0], sheets);
    const name = tile ? `“${nameOf(tile)}” on the dashboard ${open!.name}` : `the dashboard ${open!.name}`; // prettier-ignore
    commentAbout(toClaude, name, from || null);
  };
  const commentOnChart = (toClaude: boolean, { label, chart }: Float) =>
    commentAbout(toClaude, `the chart “${label}”`, chart?.reads ?? null);
  const settle = (picks: Pick[], take: boolean) => {
    // What is being typed counts first, or it would go over what is accepted.
    const { review } = workbook.getState();
    if (typing && !typing.commit({ focus: false })) return;
    // The person has not seen what it does together with what they typed.
    if (take && workbook.getState().review?.version !== review?.version)
      return setAway('What you typed counts now. Look at the new numbers, then accept.');
    const at = review?.suggestions.findIndex((s) => s.id === picks[0]?.id) ?? 0;
    const settled = source?.settle(picks, take);
    if (!settled) return;
    const [skipped] = settled.skipped;
    if (skipped) setAway(`${many(settled.skipped.length, 'change')} stayed: ${skipped.why}`);
    if (!settled.done) return;
    const moved = settled.moved.map((m) => `${m.name} is now ${m.after || 'empty'}`);
    const did = `${take ? 'Accepted' : 'Rejected'} ${many(settled.done, 'change')}. Undo brings it back.`; // prettier-ignore
    setSaid([did, ...moved].join(' '));
    // On to the next one, whose card the person can go on with.
    const left = workbook.getState().review?.suggestions ?? [];
    const next = left[Math.min(Math.max(at, 0), left.length - 1)];
    setActive(next ? { kind: 'suggestion', id: next.id } : null);
    justSettled.current = true;
  };
  const justSettled = useRef(false);
  useEffect(() => {
    // The button that was pressed went away with its card.
    if (justSettled.current && document.activeElement === document.body) {
      const next = document.querySelector<HTMLElement>(`#${REVIEW} .sc-suggestion[data-active]`);
      if (next) next.focus();
      else focusSheet();
    }
    justSettled.current = false;
  });
  const step = (by: 1 | -1) => {
    const all = review?.suggestions ?? [];
    if (!all.length) return;
    const at = all.findIndex((s) => s.id === active?.id);
    const next = all[at < 0 ? (by > 0 ? 0 : all.length - 1) : (at + by + all.length) % all.length]!;
    setActive({ kind: 'suggestion', id: next.id });
    openReview();
    const place = firstPlace(next.changes);
    if (place) showOn(place);
    setSaid(`Suggestion ${all.indexOf(next) + 1} of ${all.length}: ${next.reason}`);
  };
  /** Presses a button of the active card, which knows whether it can be accepted yet. */
  const press = (what: 'accept' | 'reject') =>
    document
      .querySelector<HTMLElement>(
        `#${REVIEW} .sc-suggestion[data-active] > header .dc-suggestion-${what}`,
      ) // prettier-ignore
      ?.click();
  const closeReview = () => {
    leaveReview();
    closeSide();
  };
  const toggleReview = () => (reviewing ? closeReview() : openReview());
  const [menu, setMenu] = useState<Shown>(null);
  const openMenu = (which: Shown) => {
    // What is being typed goes into its cell, or keeps the person there.
    if (typing?.commit() !== false) setMenu(which);
  };
  /** The keys that go through what waits in the review, the same in every canvas. */
  const waitingKeys = (e: globalThis.KeyboardEvent): boolean => {
    if (!source || asking || !(e.ctrlKey || e.metaKey) || !e.altKey || e.shiftKey) return false;
    // AltGr counts as Ctrl and Alt on some keyboards, and types a character there.
    if (!IS_MAC && e.getModifierState('AltGraph')) return false;
    if (e.code === 'KeyR') toggleReview();
    else if (e.code === 'Period') step(1);
    else if (e.code === 'Comma') step(-1);
    else if ((e.key === 'Enter' || e.key === 'Backspace') && reviewing) {
      // A key held down would go through one suggestion after the other.
      if (!e.repeat) press(e.key === 'Enter' ? 'accept' : 'reject');
    } else return false;
    return true;
  };
  // When the button or field that had the focus went away, the keys reach no part of the page. Nor do they
  // before anything had it.
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.target !== document.body || menu) return;
      const wanted = !e.repeat && commandKey(e, false);
      if (wanted) openMenu(wanted);
      else if (!waitingKeys(e)) return;
      e.preventDefault();
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  });
  const reviewKeys = (e: KeyboardEvent): boolean => {
    // AltGr counts as Ctrl and Alt on some keyboards, and types a character there.
    if (!source || asking || (!IS_MAC && e.getModifierState('AltGraph'))) return false;
    const about = (toClaude: boolean) => {
      const on = (e.target as Element).closest<HTMLElement>('[data-float]')?.dataset.float;
      const chart = on && !board && grid?.sheet.floats?.().find((f) => f.id === on);
      if (chart) commentOnChart(toClaude, chart);
      else comment(toClaude);
    };
    if (e.key === 'F2' && e.shiftKey && !e.ctrlKey && !e.metaKey) {
      about(false);
      return true;
    }
    // The keys that every canvas has. While something is typed, Alt may type a letter.
    if (!isTyping(e.target, typing ?? grid!))
      for (const [keys, toClaude] of [
        ['Alt-M', false],
        ['Alt-A', true],
      ] as const)
        if (pressesKeys(e.nativeEvent, keys) && !typesLetter(e)) {
          about(toClaude);
          return true;
        }
    if (!(e.ctrlKey || e.metaKey) || !e.altKey || e.shiftKey) return false;
    if (e.code === 'KeyM') about(false);
    else if (e.code === 'KeyK') about(true);
    else return waitingKeys(e.nativeEvent);
    return true;
  };

  /** Its own card says what the suggestion does, and has the place beside the cell. */
  const hasSuggestion = (row: number, col: number) =>
    !!review && !!id && suggestedAt(review, id, row, col);
  const hasCellCard = (row: number, col: number) =>
    !!grid &&
    (grid.sheet.cell(row, col)?.kind === 'error' || !!overAt(typedOver, grid.sheet, row, col));
  const openThread = (id: string) => {
    setActive({ kind: 'thread', id });
    openReview();
    raised.current = REVIEW;
  };

  /** Shows what a stop of a walkthrough is about, without taking the keys from where they are. */
  const goToStop = (stop: WalkStop): boolean => {
    if (!stop.sheet) return true;
    if (typing && !typing.commit({ focus: false })) return false;
    setAway(null);
    setNews(null);
    // Also after a formula that pointed at another sheet, which goes back to its own.
    setWanted(stop.sheet);
    if (sheets.some((s) => s.id === stop.sheet && s.dashboard))
      showCells(stop.sheet, !isOnBoard(stop));
    const first = stop.lit.find((lit) => 'range' in lit);
    // The formula bar shows its formula then, and Claude knows where the person is.
    if (first) controllerOf(stop.sheet).selectRange(first.range);
    return true;
  };
  const isTypingNow = useSyncExternalStore(
    useCallback((listener: () => void) => typing?.subscribe(listener) ?? (() => {}), [typing]),
    () => !!typing?.state.edit,
  );
  const isInField = useSyncExternalStore(onFocus, isInPanelField);
  const walks = state.walks ?? NO_WALKS;
  const [cameByLink] = useState(!!sought || !!link);
  const { walking, start, step: walkTo, close: endWalk } = useWalk({
    walks,
    words,
    isFree: ready && !isTypingNow && !isInField && !asking && !menu && !sizing && !linking,
    isElsewhere: cameByLink,
    go: goToStop,
    say: setSaid,
  }); // prettier-ignore
  const walkCard = useRef<WalkHandle>(null);
  const stop = walking?.walk.stops[walking.at];
  const closeWalk = () => {
    const had = !!document.activeElement?.closest('.sc-walk');
    endWalk();
    if (had) focusSheet();
  };
  const askAboutStop = (stop: WalkStop) => {
    const on = sheets.find((s) => s.id === stop.sheet);
    const [first] = stop.lit;
    if (!source || !on || !first) return;
    if ('tile' in first) return commentAbout(true, `“${first.label}” on the dashboard ${on.name}`, null); // prettier-ignore
    if ('chart' in first) return commentAbout(true, `the chart “${first.label}”`, null);
    if (typing && !typing.commit({ focus: false })) return;
    const ranges = stop.lit.flatMap((lit) => ('range' in lit ? [lit.range] : []));
    const pins = source.pin(ranges.map((range) => ({ sheet: on.id, range })));
    if (!pins) return;
    setDraft({ toClaude: true, on: pins, where: litWords(stop) });
    openReview();
  };
  const dropWalk = (walk: Walk) => {
    if (edit({ type: 'dropwalk', id: walk.kept! }))
      setSaid(`The walkthrough ${walk.name} is removed. Undo brings it back.`);
  };

  // Rows may have moved since the check, and then its marks would be on other cells. They stay for the
  // moment until a quick one runs again, or they would blink at each edit.
  const findings = front === 'check' && check && !check.waits ? check.findings : null;
  const overlays = useMemo(() => {
    const all = [
      // The open check marks these cells itself.
      grid && (findings ? null : typedOverlay(typedOver, grid.sheet)),
      ...(id && review ? reviewOverlays(review, id, active) : []),
      id && findings ? checkOverlay(findings, id) : null,
      cells && front === cells ? panelOverlay(marked, BESIDE[cells]) : null,
      grid && foundOverlay(found, grid),
      id && grid ? claudeOverlay(claude, id, grid) : null,
      id && stop ? walkOverlay(stop, id) : null,
    ];
    return all.filter((o) => o !== null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    claude,
    id,
    grid,
    found,
    marked,
    cells,
    front,
    typedOver,
    review?.suggestions,
    review?.threads,
    active,
    findings,
    stop,
  ]);

  const panelProps = (grid: GridController) => ({
    grid,
    readOnly: readOnly || !!asking,
    asked,
    hidden: front !== cells,
    onClose: closeBeside,
    onShow: setMarked,
    say: setSaid,
  });

  const exporting = useExport();
  // The card outlives this render, and by then the page may show something else.
  const toCells = useRef(showRange);
  useEffect(() => {
    toCells.current = showRange;
  });
  const csvNow = () => {
    // What is being typed goes along here too.
    if (typing?.commit({ focus: false }) !== false && grid) saveCsv(grid.sheet);
  };
  const exportNow = (dashboard?: string) => {
    // What is being typed goes along, or keeps the person where they are.
    if (typing?.commit({ focus: false }) === false) return;
    exporting.start(dashboard === undefined ? 'Excel file' : 'web page', async (stop) => {
      const { warnings, notes, ...made } = await workbook.exportFile!(stop, dashboard);
      const looks = [
        ...warnings.map(({ address, message }) => ({
          words: `\`${address}\`: ${message}`,
          go: { label: 'Show me', run: () => toCells.current(address) },
        })),
        ...notes.map((words) => ({ words })),
      ];
      return { ...made, looks };
    });
  };

  const { charts } = workbook;
  const editChart = (float: Float) => {
    if (!typing?.commit({ focus: false })) return;
    asked.current = true;
    setCharting(float.id);
    setBeside('floats');
    setLatest('beside');
    setTrail([]);
  };
  const renderChart = (float: Float) =>
    charts &&
    grid && (
      <FloatingChart
        float={float}
        grid={grid}
        charts={charts}
        say={(words, failed) => (failed ? setAway(words) : setSaid(words))}
        onEdit={() => editChart(float)}
        {...(source && !asking && { onComment: (to) => commentOnChart(to, float) })}
        onDuplicate={(id) => {
          inserted.current = id;
          setSaid('Duplicated.');
          setTimeout(toChart);
        }}
        onRemove={() => {
          grid.removeFloat(float);
          // Its menu goes with it, and the focus would too.
          type.current = true;
        }}
      />
    );

  if (!ready || !grid || !open)
    return <Unopened problem={state.problem} offline={connection === 'offline'} />;

  // Wherever nothing under a right click has a menu of its own.
  const pageMenu = menuOf([
    [
      {
        label: 'Undo',
        icon: Undo2,
        keys: 'Mod-Z',
        off: readOnly || !state.canUndo,
        act: () => act('undo'),
      },
      {
        label: 'Redo',
        icon: Redo2,
        keys: 'Mod-Shift-Z',
        off: readOnly || !state.canRedo,
        act: () => act('redo'),
      },
    ],
    board ? [] : [{ label: 'Find', icon: Search, keys: 'Mod-F', act: () => find(false) }],
    source && !board
      ? [
          {
            label: 'Comment',
            icon: MessageSquare,
            keys: 'Alt-M',
            off: readOnly || !!asking,
            act: () => comment(false),
          },
          {
            label: AI_COMMANDS.ask,
            icon: Sparkles,
            keys: 'Alt-A',
            off: readOnly || !!asking,
            act: () => comment(true),
          },
        ]
      : [],
    [
      { label: 'Command menu', icon: CommandIcon, keys: 'Mod-K', act: () => openMenu('commands') },
      { label: 'Keyboard shortcuts', keys: 'Mod-/', act: () => openMenu('keys') },
    ],
  ]);

  const onSheet = {
    grid,
    readOnly,
    onExplain:
      explainer && !asking
        ? () => explain({ cell: addressOf(open.name, grid.state.selection.active) })
        : undefined,
    tables,
    limits,
    rules,
    names,
    onFit: (axis: 'row' | 'col') => handle.current?.fit(axis),
    onSize: setSizing,
    onProblem: setAway,
    say: setSaid,
    links: { open: (to?: string) => follow(grid.state.selection.active, to), ask: askLink }, // prettier-ignore
    onComment: source && !asking ? comment : undefined,
    commented: () => {
      const { row, col } = grid.state.selection.active;
      const thread = review && !asking ? commentAt(review, open.id, row, col) : null;
      return thread && (() => openThread(thread.id));
    },
  };
  const toSheet = (by: 1 | -1) => {
    const all = sheets.filter((s) => !s.hidden);
    const next = all[all.indexOf(open) + by];
    if (next) show(next.id, true);
  };
  const toTitle = () => setTimeout(() => document.querySelector<HTMLInputElement>('.dc-title-field')?.select()); // prettier-ignore
  /** Everything that can be done here now. */
  const commands = () => {
    const none = !review?.suggestions.length;
    const some = (when: unknown, ...entries: Entry[]) => (when ? entries : []);
    return [
      ...commandsOf('Edit', [
        { label: 'Undo', icon: Undo2, keys: 'Mod-Z', off: readOnly || !state.canUndo, act: () => act('undo') }, // prettier-ignore
        { label: 'Redo', icon: Redo2, keys: 'Mod-Shift-Z', off: readOnly || !state.canRedo, act: () => act('redo') }, // prettier-ignore
        {
          label: 'Print',
          keys: 'Mod-P',
          words: ['pdf', 'paper', 'print area'],
          act: () => print(null),
        },
        ...some(!board && grid && !isOneCell(grid.state.selection, grid.state), { label: 'Print selected cells', words: ['print selection', 'print range', 'pdf'], act: () => print(grid!.state.selection.ranges.at(-1)!) }), // prettier-ignore
        ...some(!board, { label: 'Find', icon: Search, keys: 'Mod-F', words: ['search'], act: () => find(false) }, { label: 'Find and replace', keys: 'Mod-H', act: () => find(true) }), // prettier-ignore
      ]),
      ...commandsOf('Edit', [
        { label: 'Rename the sheet', words: ['name', 'tab'], off: locked, act: () => setRenames(renames + 1) }, // prettier-ignore
        ...some(!board && !asking && grid, { label: 'Insert checkboxes', words: ['checkbox', 'check box', 'tick box', 'to do'], off: locked, act: () => grid!.insertChecks() }), // prettier-ignore
        { label: 'Rename the workbook', words: ['name', 'title'], off: readOnly, act: toTitle },
      ]),
      ...(board || asking
        ? []
        : sheetCommands({ ...onSheet, isOpen: () => onScreen.current === grid })),
      ...commandsOf(AI, [
        ...some(board && source, { label: AI_COMMANDS.ask, icon: Sparkles, keys: 'Alt-A', off: readOnly, act: () => comment(true) }, { label: 'Comment', icon: MessageSquare, keys: 'Alt-M', off: readOnly, act: () => comment(false) }), // prettier-ignore
        // What there is no button for, and people look for by these names.
        ...some(!board && source && !asking, ...CHORES.map(([label, ask, words]) => ({ label, words, off: readOnly, act: () => askFor(ask) }))), // prettier-ignore
        ...some(workbook.undoClaude, { label: AI_COMMANDS.undo, icon: Undo2, keys: 'Alt-Z', off: readOnly || !state.canUndoClaude, act: undoClaude }), // prettier-ignore
        ...some(walking, { label: 'Next stop of the walkthrough', off: !walking || walking.at === walking.walk.stops.length - 1, act: () => walkTo(walking!.at + 1) }, { label: 'Previous stop of the walkthrough', off: !walking?.at, act: () => walkTo(walking!.at - 1) }, { label: 'Close the walkthrough', act: closeWalk }), // prettier-ignore
        ...walks.kept.map((walk) => ({ id: `walk ${walk.id}`, label: `Walkthrough: ${walk.name}`, icon: Presentation, words: ['tour', 'guide', 'show me round'], act: () => start(walk) })), // prettier-ignore
        ...walks.kept.map((walk) => ({ id: `drop walk ${walk.id}`, label: `Remove the walkthrough ${walk.name}`, words: ['delete', 'tour', 'guide'], off: locked, act: () => dropWalk(walk) })), // prettier-ignore
        ...some(source, { label: 'Next suggestion', keys: 'Mod-Alt-.', off: none, act: () => step(1) }, { label: 'Previous suggestion', keys: 'Mod-Alt-,', off: none, act: () => step(-1) }), // prettier-ignore
      ]),
      ...(board || asking ? [] : formatCommands(grid, state.formats, readOnly, setNews)),
      ...(board || asking
        ? []
        : commandsOf('Rows and columns', sizeEntries({ ...onSheet, axes: grid.wholeLines ? [grid.wholeLines === 'row' ? 'col' : 'row'] : ['col', 'row'] }))), // prettier-ignore
      ...commandsOf('Insert', [
        { label: 'New sheet', words: ['add', 'tab'], off: locked, act: addSheet },
        { label: 'Duplicate the sheet', words: ['copy', 'tab'], off: locked, act: () => duplicate(open.id) }, // prettier-ignore
        ...some(!board, { label: 'Sum', icon: Sigma, keys: 'Alt-=', words: ['autosum', 'total', 'add up'], off: locked, act: () => grid.startSum() }), // prettier-ignore
        ...(board
          ? []
          : CHARTS.map(({ kind, name }) => ({
              label: `${name} chart of the selected cells`,
              words: ['graph', 'insert', 'plot'],
              off: locked,
              act: () => {
                addChart(kind);
                setTimeout(toChart);
              },
            }))),
        ...(board
          ? []
          : SPARKS.map(({ kind, name }) => ({
              label: name,
              words: ['chart', 'graph', 'insert', 'small', 'trend'],
              off: locked,
              act: () => {
                addSparks(kind);
                setTimeout(focusSheet);
              },
            }))),
      ]),
      ...commandsOf('View', [
        ...some(open.dashboard && workbook.dashboard && !asking, {
          label: board ? 'Show cells' : 'Show dashboard',
          act: () => {
            if (typing?.commit({ focus: false })) showCells(open.id, !!board);
          },
        }),
        ...some(source, { label: 'Suggestions and comments', icon: MessageSquare, keys: REVIEW_KEYS.open, words: ['review'], act: openReview }), // prettier-ignore
        ...some(workbook.scenarios, { label: 'What if', icon: Workflow, words: ['scenario', 'goal seek', 'sensitivity'], act: () => openSide('scenarios') }), // prettier-ignore
        ...some(workbook.checker, { label: 'Check the workbook', icon: TriangleAlert, words: ['audit', 'errors', 'mistakes'], act: () => openSide('check') }), // prettier-ignore
        ...sheets
          .filter((s) => !s.hidden && s !== open)
          .map((s) => ({ id: `sheet ${s.id}`, label: `Go to ${s.name}`, words: ['sheet', 'tab', 'open'], act: () => void show(s.id, true) })), // prettier-ignore
        { label: 'Next sheet', keys: 'Mod-Alt-PageDown', act: () => toSheet(1) },
        { label: 'Previous sheet', keys: 'Mod-Alt-PageUp', act: () => toSheet(-1) },
        { label: 'Keyboard shortcuts', keys: 'Mod-/', words: ['help'], act: () => setMenu('keys') },
      ]),
      ...themes,
      ...commandsOf('File', [
        { label: 'All files', words: ['home', 'open', 'new', 'workbooks', 'recent'], act: () => location.assign(allFiles) }, // prettier-ignore
        { label: 'All workbooks', words: ['list', 'excel', 'import'], act: () => location.assign('./') }, // prettier-ignore
        ...some(workbook.exportFile, { label: 'Export to Excel', words: ['download', 'save as', 'xlsx'], off: !canExport, act: () => exportNow() }), // prettier-ignore
        ...some(!board, { label: 'Save this sheet as CSV', words: ['download', 'comma', 'text', 'export'], act: csvNow }), // prettier-ignore
        ...some(board && workbook.exportFile, { label: 'Export this dashboard as a web page', words: ['download', 'html', 'share'], off: !canExport, act: () => exportNow(open.name) }), // prettier-ignore
      ]),
    ];
  };

  const locked = readOnly || !!asking;
  /** One command for the bar. What is typed next belongs in the cells, unless it opened something else. */
  const inBar = (entry: Entry): Command => {
    const [one] = commandsOf('', [entry]);
    return {
      ...one!,
      run: () => {
        entry.act();
        setTimeout(() => document.activeElement?.closest('.dc-topbar') && focusSheet());
      },
    };
  };
  const pressed = (act: () => void) => (e?: { detail: number }) => clicked(e ?? { detail: 1 }, act);
  const own = [
    ...(open.dashboard && workbook.dashboard && !asking
      ? [
          inBar({
            label: board ? 'Show cells' : 'Show dashboard',
            icon: board ? Table : ChartColumn,
            act: () => {
              if (typing?.commit({ focus: false })) showCells(open.id, !!board);
            },
          }),
        ]
      : []),
    ...(workbook.scenarios
      ? [
          {
            ...inBar({
              label: 'What if',
              icon: Workflow,
              act: () => {},
            }),
            checked: front === 'scenarios',
            run: () => (front === 'scenarios' ? closeSide() : openSide('scenarios')),
          },
        ]
      : []),
  ];
  const onSuggestion = reviewing && active?.kind === 'suggestion';
  // While a file is made, another is not begun.
  const canExport = !!workbook.exportFile && connection !== 'offline' && exporting.phase?.at !== 'working'; // prettier-ignore
  const exportGroups = () => [
    [
      ...(board && workbook.exportFile
        ? [inBar({ label: 'This dashboard as a web page', off: !canExport, act: () => exportNow(open.name) })] // prettier-ignore
        : []),
      ...(workbook.exportFile
        ? [inBar({ label: 'Workbook as an Excel file', off: !canExport, act: () => exportNow() })]
        : []),
      ...(board ? [] : [inBar({ label: 'This sheet as CSV', act: csvNow })]),
    ],
  ];

  const page = (
    <TooltipProvider>
      <div
        className="sc-page"
        data-dashboard={board ? '' : undefined}
        // Before the grid, which has its own use for some of these keys.
        onKeyDownCapture={(e) => {
          const undoing = undoKey(e);
          const inCells = !board && !!(e.target as Element).closest(`#${PANEL}`);
          const wanted = commandKey(e.nativeEvent, inCells);
          // The rest of the page waits behind what is open over it, although its keys come by here.
          if (menu && !wanted) return;
          // Excel's own Ctrl+Page Up and Page Down change the browser's tab, so Alt goes with them.
          if (wanted) {
            if (e.repeat) return e.preventDefault();
            // Elsewhere this key makes a link of the words that are selected, and so it does here.
            if (!menu && wanted === 'commands' && !linking && typing?.canLinkWords) {
              e.preventDefault();
              return askLink();
            }
            // Its own key closes it again. The other waits, or the way back to the sheet would be lost.
            if (!menu) openMenu(wanted);
            else if (wanted === menu) setMenu(null);
          } else if (e.key === 'Enter' && isTitle(e.target) && !isComposing(e)) {
            // Leaving the title takes it, and the keyboard goes on in the sheet, or in what was being typed.
            if (typing?.state.edit) typing.takeFocus();
            else focusSheet();
          } else if ((e.ctrlKey || e.metaKey) && e.altKey && /^Page(Up|Down)$/.test(e.key)) {
            toSheet(e.key === 'PageUp' ? -1 : 1);
          } else if (
            (e.ctrlKey || e.metaKey) &&
            !e.altKey &&
            !e.shiftKey &&
            e.key.toLowerCase() === 'a' &&
            !inCells &&
            !isField(e.target)
          ) {
            // All words of the page are never what is meant. Of a comment or a suggestion, they can be.
            const card = (e.target as Element).closest('article, .dc-comment-card, .dc-thread');
            if (card) getSelection()?.selectAllChildren(card);
          } else if (e.altKey && e.shiftKey && e.code === 'KeyC') showClaude();
          else if (workbook.undoClaude && claudeKey(e) && !isTyping(e.target, typing ?? grid))
            undoClaude();
          else if (!board && findKey(e)) find(findKey(e) === 'replace');
          else if (tables && !board && !asking && tablesKey(e)) tables.toggle();
          else if (e.key === 'F6' && !e.ctrlKey && !e.altKey && !e.metaKey) {
            if (typing?.commit({ focus: false }) !== false)
              toPart(e.currentTarget, e.shiftKey ? -1 : 1, focusSheet);
          } else if (reviewKeys(e)) {
            // It did what the key asks.
          } else if (undoing && !isTyping(e.target, typing ?? grid)) act(undoing);
          else return;
          e.preventDefault();
          e.stopPropagation();
        }}
      >
        <CanvasShell
          mainId="sc-main"
          skipLabel="Skip to the sheet"
          offline={connection === 'offline'}
        >
          <CanvasBar
            title={
              <TitleField
                label="Workbook"
                homeLabel="All files"
                homeHref={allFiles}
                title={state.name}
                editable={!readOnly}
                onRename={(name) => {
                  // A cell that is being typed in can stay open: this changes no cells.
                  workbook.apply({ type: 'title', name });
                  setSaid(`The workbook is called ${name} now.`);
                }}
              />
            }
            insert={
              <InsertMenu
                grid={board ? null : grid}
                readOnly={locked}
                onChart={addChart}
                onSparks={addSparks}
                onTable={tables && !tables.open ? tables.toggle : undefined}
                onSheet={addSheet}
                onCharted={toChart}
                onDone={focusSheet}
              />
            }
            undo={{ ...inBar({ label: 'Undo', keys: 'Mod-Z', off: readOnly || !state.canUndo, act: () => act('undo') }), run: pressed(() => act('undo')) }} // prettier-ignore
            redo={{ ...inBar({ label: 'Redo', keys: 'Mod-Shift-Z', off: readOnly || !state.canRedo, act: () => act('redo') }), run: pressed(() => act('redo')) }} // prettier-ignore
            {...(own.length > 0 && {
              own: {
                show: own.map((one) => (
                  <BarOwn
                    key={one.id}
                    command={one}
                    {...(one.title === 'What if' && { panel: SCENARIOS })}
                  />
                )),
                entries: [own],
              },
            })}
            claude={{
              ...(source && { ask: inBar({ label: AI_COMMANDS.ask, icon: Sparkles, keys: 'Alt-A', off: locked, act: () => comment(true) }) }), // prettier-ignore
              undo: inBar({ label: AI_COMMANDS.undo, icon: Undo2, keys: 'Alt-Z', off: readOnly || !state.canUndoClaude, act: undoClaude }), // prettier-ignore
              ...(source &&
                review && {
                  mode: {
                    value: review.mode,
                    says: MODES,
                    disabled: readOnly,
                    onChange: (to) => source.setMode(to),
                  },
                }),
              ...(state.hears !== undefined && { hears: { listening: state.hears } }),
            }}
            review={{
              suggestions: waiting,
              comments: talking,
              open: reviewing,
              panel: REVIEW,
              // Only what opens it leaves the keys to the panel.
              toggle: { ...inBar({ label: 'Suggestions and comments', keys: REVIEW_KEYS.open, off: !source, act: toggleReview }), run: toggleReview }, // prettier-ignore
              groups: [
                source
                  ? reviewCommands({
                      enabled: waiting > 0,
                      next: () => step(1),
                      previous: () => step(-1),
                      accept: () => press('accept'),
                      reject: () => press('reject'),
                      canAccept: !readOnly && onSuggestion,
                      canReject: !readOnly && onSuggestion,
                    })
                  : [],
                workbook.checker
                  ? [{ ...inBar({ label: 'Check the workbook', icon: TriangleAlert, act: () => (front === 'check' ? closeSide() : openSide('check')) }), checked: front === 'check' }] // prettier-ignore
                  : [],
              ].filter((group) => group.length),
            }}
            view={
              walks.kept.length
                ? [
                    [
                      {
                        id: 'walks',
                        title: 'Walkthroughs',
                        icon: <Presentation size={ICON_SIZE.lg} aria-hidden="true" />,
                        within: [
                          walks.kept.map((walk) => offer(walk.id, walk.name!, () => start(walk))),
                        ],
                      },
                    ],
                  ]
                : []
            }
            commandMenu={{ ...inBar({ label: 'Command menu', keys: 'Mod-K', act: () => {} }), run: () => openMenu('commands') }} // prettier-ignore
            shortcuts={{ ...inBar({ label: 'Keyboard shortcuts', keys: 'Mod-/', act: () => {} }), run: () => openMenu('keys') }} // prettier-ignore
            exports={{ groups: exportGroups() }}
            saved={saved}
          />
          <ConnectionNoticeSlot>
            {connection === 'offline' && !state.stopped && (
              <ConnectionNotice tone="offline">
                The canvas has stopped.{' '}
                {ready
                  ? 'Your workbook stays here, and is saved once it is back.'
                  : 'Your workbook opens once it is back.'}
              </ConnectionNotice>
            )}
          </ConnectionNoticeSlot>
          <div className="sc-body">
            <main id="sc-main" className="sc-main" tabIndex={-1}>
              <h1 className="dc-sr-only">{state.name}</h1>
              {board ? (
                <div
                  id={PANEL}
                  ref={panel}
                  role="tabpanel"
                  aria-labelledby={`sc-tab-${open.id}`}
                  className="sc-sheet sc-dashboard"
                  tabIndex={0}
                  onFocus={(event) =>
                    event.target === event.currentTarget && setInTile({ tile: null })
                  }
                >
                  <Dashboard
                    key={open.id}
                    source={board}
                    readOnly={readOnly}
                    goTo={link?.sheet === open.id ? link.tile : null}
                    onArrive={(found) => {
                      linkUsed();
                      if (!found) setAway('The tile that the link opens is gone.');
                    }}
                    onTile={(tile) => setInTile({ tile })}
                    linkTo={(tile) => linkTo(open.id, tile)}
                    onShowCells={showRange}
                    onCells={() => showCells(open.id)}
                    onAsked={followAsked}
                    {...(source && !readOnly && { onComment: commentOnTile })}
                    {...(explainer && {
                      onExplain: (what) =>
                        explain(
                          'tile' in what
                            ? { sheet: open.id, request: ++requests.current, ...what }
                            : what,
                        ),
                    })}
                  />
                </div>
              ) : (
                <>
                  <FormatBar
                    grid={grid}
                    look={look}
                    formats={state.formats}
                    readOnly={readOnly || !!asking}
                    rules={rules}
                    limits={limits}
                    tables={tables}
                    tell={setNews}
                    onFind={() => find(false)}
                    onLink={askLink}
                    onDone={() => handle.current?.focus()}
                  />
                  <FormulaBar grid={typing ?? grid} elsewhere={goElsewhere} />
                  <div className="sc-beside">
                    <SheetMenu {...onSheet} onDone={() => handle.current?.focus()}>
                      <div
                        id={PANEL}
                        role="tabpanel"
                        aria-labelledby={`sc-tab-${open.id}`}
                        className="sc-sheet"
                      >
                        <Grid
                          key={open.id}
                          ref={handle}
                          grid={grid}
                          label={open.name}
                          look={look}
                          overlays={overlays}
                          renderFloat={workbook.charts && renderChart}
                          onRefused={setAway}
                          onOpenFloat={readOnly ? undefined : editChart}
                          renderHeader={(cell) => (
                            <HeaderMenu
                              key={`${cell.row}-${cell.col}`}
                              grid={grid}
                              cell={cell}
                              say={setSaid}
                            />
                          )}
                          onHover={(cell) => {
                            pointer.current.hover?.(cell);
                            cellCard.current?.hover(cell);
                          }}
                          onFollow={follow}
                          onView={() => {
                            pointer.current.view?.();
                            cellCard.current?.place();
                            walkCard.current?.place();
                          }}
                        >
                          {explainer && !asking && !walking && (
                            <CellCard
                              ref={cellCard}
                              grid={grid}
                              within={handle}
                              sheet={open.name}
                              source={explainer}
                              readOnly={readOnly}
                              typedOver={typedOver}
                              // A comment comes before a link, and what is wrong with the cell before both.
                              hasOther={(row, col) => hasSuggestion(row, col) || (!hasCellCard(row, col) && !!review && !!commentAt(review, open.id, row, col))} // prettier-ignore
                              onFix={fix}
                              onPutBack={putBack}
                              onExplain={(cell) => explain({ cell })}
                              onShowCells={showRange}
                              onFollow={follow}
                              onEditLink={setLinking}
                            />
                          )}
                          {source && review && waiting + talking > 0 && !asking && !walking && (
                            <HoverCard
                              state={review}
                              review={source}
                              grid={grid}
                              sheet={open.id}
                              handle={handle}
                              pointer={pointer}
                              hasOther={hasCellCard}
                              onOpen={reviewing ? undefined : openThread}
                            />
                          )}
                        </Grid>
                      </div>
                    </SheetMenu>
                    {cells === 'rules' && (
                      <RulesPanel key={open.id} look={look} {...panelProps(grid)} />
                    )}
                    {cells === 'tables' && <TablesPanel key={open.id} {...panelProps(grid)} />}
                    {cells === 'names' && state.names && (
                      <NamesPanel
                        key={open.id}
                        {...panelProps(grid)}
                        names={state.names}
                        sheetName={referenceTo(open.name, '')}
                        onEdit={edit}
                        onGo={(name) => showRange(name.refersTo)}
                      />
                    )}
                    {cells === 'limits' && <LimitsPanel key={open.id} {...panelProps(grid)} />}
                    {charts && charted && charted.chart && (
                      <ChartPanel
                        key={charted.id}
                        float={charted}
                        sheet={open.id}
                        look={look}
                        charts={charts}
                        onRefused={setAway}
                        {...panelProps(grid)}
                      />
                    )}
                  </div>
                  {!board && grid && open && (
                    <PrintedSheet
                      sheet={grid.sheet}
                      name={open.name}
                      font={look?.font?.family}
                      part={printing}
                      tell={setNews}
                    />
                  )}
                  {finding && (
                    <FindBar
                      ref={finder}
                      grid={grid}
                      open={open.id}
                      sheets={findable}
                      onGo={goToFound}
                      onReplace={replaceFound}
                      readOnly={readOnly || !!asking}
                      replacing={finding === 'replace'}
                      onReplacing={() => setFinding('replace')}
                      onClose={() => {
                        setFinding(null);
                        handle.current?.focus();
                      }}
                      onFound={setFound}
                    />
                  )}
                </>
              )}
              {left.length > 0 ? (
                <LeftBehind
                  notes={left}
                  onClose={() => {
                    workbook.leftBehind?.forget();
                    setLeft([]);
                    focusSheet();
                  }}
                />
              ) : (
                grid &&
                !board &&
                !asking &&
                !readOnly &&
                workbook.words &&
                sheets.length === 1 && (
                  <Beginning workbook={workbook} grid={grid} say={setSaid} onFailed={setAway} />
                )
              )}
              {walking && stop && (
                <WalkCard
                  ref={walkCard}
                  {...walking}
                  sheets={sheets}
                  grid={board ? null : grid}
                  handle={handle}
                  panel={PANEL}
                  isHere={stop.sheet === id && !!board === isOnBoard(stop)}
                  onStep={walkTo}
                  onShow={() => walkTo(walking.at)}
                  onShowCells={showRange}
                  onAsk={
                    source && !readOnly && !asking && stop.sheet
                      ? () => askAboutStop(stop)
                      : undefined
                  }
                  onClose={closeWalk}
                />
              )}
              <Tabs
                sheets={sheets}
                open={open.id}
                claude={claude?.sheet}
                readOnly={readOnly || !!asking}
                controls={PANEL}
                onOpen={show}
                onEdit={edit}
                onAdd={addSheet}
                onDuplicate={duplicate}
                rename={renames}
                say={setSaid}
              />
            </main>
            {source && review && (side === 'review' || keeping) && (
              <ReviewPanel
                id={REVIEW}
                hidden={!reviewing}
                state={review}
                review={source}
                grid={grid}
                sheet={open.id}
                active={active}
                draft={draft}
                filled={filled}
                readOnly={readOnly || !!asking}
                hears={state.hears}
                seen={state.seen}
                onActive={setActive}
                onDraft={(to) => {
                  setDraft(to);
                  if (!to) focusSheet();
                }}
                onSettle={settle}
                onShow={showOn}
                cite={(text, here) => (
                  <CitedText text={text} sheets={sheets} here={here} onShowCells={showRange} />
                )}
                onClose={closeReview}
              />
            )}
            {workbook.scenarios && side === 'scenarios' && (
              <WhatIfPanel
                id={SCENARIOS}
                hidden={front !== 'scenarios'}
                source={workbook.scenarios}
                grid={grid}
                sheet={open.id}
                readOnly={readOnly || !!asking}
                picking={!board}
                onShowCells={showRange}
                onRefused={setAway}
                say={setSaid}
                onClose={closeSide}
              />
            )}
            {side === 'check' && (
              <aside className="sc-aside">
                <CheckPanel
                  id={CHECK}
                  hidden={front !== 'check'}
                  check={check}
                  sheets={sheets}
                  onShowCells={showRange}
                  onMarkInputs={(places) =>
                    workbook.applyTogether(
                      [...new Set(places.map((at) => at.sheet))].map((sheet) => ({
                        sheet,
                        edits: [
                          {
                            type: 'look',
                            ranges: places.filter((at) => at.sheet === sheet).map((at) => at.range),
                            role: 'input',
                          },
                        ],
                      })),
                    )
                  }
                  onClose={closeSide}
                />
              </aside>
            )}
            {explainer && trail.length > 0 && (
              <aside className="sc-aside">
                <ExplainPanel
                  source={explainer}
                  sheets={sheets}
                  trail={trail}
                  onTrail={setTrail}
                  onShowCells={showRange}
                  onFix={readOnly || asking ? undefined : fix}
                  onClose={closeExplain}
                />
              </aside>
            )}
          </div>
          <Commands
            shown={menu}
            onShow={setMenu}
            list={commands}
            onDone={() => handle.current?.focus()}
          />
          {sizing && grid && (
            <Ask
              title={sizing === 'col' ? 'Column width' : 'Row height'}
              label="Size in pixels"
              hint={`From ${SIZES[0]} to ${SIZES[1]}. All selected ${sizing === 'col' ? 'columns' : 'rows'} get it.`}
              value={String(
                grid.state[sizing === 'col' ? 'cols' : 'rows'].sizeOf(
                  grid.state.selection.active[sizing],
                ),
              )}
              shows={(text) => (sizeIn(text) ? `${sizeIn(text)} pixels` : null)}
              problem={`A whole number from ${SIZES[0]} to ${SIZES[1]}.`}
              onTake={(text) => grid.resizeSelected(sizing, sizeIn(text)!)}
              onClose={() => setSizing(null)}
              onClosed={focusSheet}
            />
          )}
          {linking && grid && open && (
            <Ask
              title={
                linking === 'words'
                  ? linkedNow
                    ? 'Change the link of these words'
                    : 'Link these words'
                  : linkedNow
                    ? 'Change the link'
                    : 'Add a link'
              }
              remove={linking === 'words' && linkedNow ? () => typing?.linkWords(null) : undefined}
              label="Where it leads"
              hint="A web address, a mail address, or cells such as Plan!B4."
              value={linkedNow ? (placeIn(linkedNow) ?? linkedNow) : ''}
              shows={(text) => opens(text, open.name, sheets)}
              problem="This is no address, and no cells of this workbook."
              onTake={leadTo}
              onClose={() => setLinking(null)}
              onClosed={focusSheet}
            />
          )}
          <ExportCard phase={exporting.phase} onClose={exporting.close} onLost={focusSheet} />
          <StatusBarShell>
            <ClaudeStatus status={claude?.status ?? null} />
            {reachable && claude?.range && (
              <button type="button" className="sc-link" onClick={showClaude}>
                Show me
              </button>
            )}
            <span role="status" className="sc-busy">
              {doing}
            </span>
            <span role="status">{!state.refused && !away && news}</span>
            {/* Always there, so that screen readers hear what is put in it. */}
            <span role="alert" className="sc-refused">
              {state.refused ?? away}
            </span>
            {state.notice && (
              <span className="sc-notice">
                <Info size={ICON_SIZE.md} aria-hidden="true" />
                {state.notice}
              </span>
            )}
            <StatusGroup>{!board && <Selected grid={grid} />}</StatusGroup>
          </StatusBarShell>
          {board ? (
            <ShareTile sheet={open.id} at={inTile} workbook={workbook} />
          ) : (
            <Share grid={grid} sheet={open.id} workbook={workbook} />
          )}
          <div role="status" className="dc-sr-only">
            {said}
          </div>
        </CanvasShell>
      </div>
    </TooltipProvider>
  );
  return (
    <KeeperContext value={workbook.words}>
      <PageMenu groups={pageMenu}>{page}</PageMenu>
    </KeeperContext>
  );
}

/** The sizes that a row or column can be given by hand. */
const SIZES = [8, 2000] as const;
const sizeIn = (text: string): number | null => {
  const size = /^\d+$/.test(text) ? Number(text) : 0;
  return size >= SIZES[0] && size <= SIZES[1] ? size : null;
};

/** Option is no AltGr there, although some browsers report it as one. */
const IS_MAC = /Mac|iPhone|iPad/.test(navigator.platform);

/** Ctrl+F finds and Ctrl+H replaces, as in Excel. On a Mac, Command+H hides the app, so Ctrl stays. */
function findKey(e: KeyboardEvent): 'find' | 'replace' | null {
  if (e.altKey || e.shiftKey) return null;
  const key = e.key.toLowerCase();
  if (key === 'h' && e.ctrlKey) return 'replace';
  return key === 'f' && (e.ctrlKey || e.metaKey) ? 'find' : null;
}

/** As in other spreadsheets on the web, since a browser keeps Excel's own Ctrl+T for its tabs. */
const tablesKey = (e: KeyboardEvent): boolean =>
  (e.ctrlKey || e.metaKey) &&
  e.altKey &&
  !e.shiftKey &&
  e.code === 'KeyT' &&
  // The key that types a third character counts as both in Windows.
  !(e.ctrlKey && e.getModifierState('AltGraph'));

/** Alt+Z. A Mac writes an omega with it, unless the keyboard has a letter there, which is typed then. */
const claudeKey = (e: KeyboardEvent): boolean =>
  e.altKey && !e.shiftKey && !e.ctrlKey && !e.metaKey && /^[zZΩ]$/.test(e.key);

/** On a Mac, Option writes letters, such as an ą in Polish. The å that a key for A has there is none here. */
const typesLetter = (e: KeyboardEvent): boolean =>
  IS_MAC && /^\p{Script=Latin}$/u.test(e.key) && !/^[aåm]$/i.test(e.key);

/** Whether a field has the keys that would go with its sheet. What is typed in a comment is kept. */
function isInPanelField(): boolean {
  const now = document.activeElement;
  return !!now?.matches(TYPED) && !now.closest(`#${PANEL}, #${REVIEW}`);
}
function onFocus(changed: () => void): () => void {
  // While the focus goes from one field to the next, it is nowhere for a moment.
  const later = () => setTimeout(changed);
  document.addEventListener('focusin', changed);
  document.addEventListener('focusout', later);
  return () => {
    document.removeEventListener('focusin', changed);
    document.removeEventListener('focusout', later);
  };
}

const isTitle = (target: EventTarget) => (target as HTMLElement).matches('.dc-title-field');

/** Whether Enter takes a word that an input method offers. Safari ends the composing before it. */
const isComposing = (e: KeyboardEvent) => e.nativeEvent.isComposing || e.keyCode === 229;

function undoKey(e: KeyboardEvent): 'undo' | 'redo' | null {
  if (!(e.ctrlKey || e.metaKey) || e.altKey) return null;
  const key = e.key.toLowerCase();
  if (key === 'z') return e.shiftKey ? 'redo' : 'undo';
  return key === 'y' ? 'redo' : null;
}

/** Whether text is being typed, which has its own undo. The active cell's field is not, until it is open. */
function isTyping(target: EventTarget, grid: GridController): boolean {
  if (grid.state.edit) return true;
  const el = target as HTMLElement;
  return el.matches(TYPED) && !el.closest(`#${PANEL}`);
}
/** A box to tick or a color has no undo of its own. */
const TYPED = 'textarea, input:not([type="radio"], [type="checkbox"], [type="range"], [type="color"], [type="button"])'; // prettier-ignore

/** The parts of the page, in the order of the screen. Charts lie on the cells, and are a part of their own. */
const PARTS = ['.dc-topbar', '.sc-format', '.sg-bar', `#${PANEL}`, '[data-float]', '.sc-walk', '.sc-tabs', '.sc-review, .sc-aside > *']; // prettier-ignore

/** Moves the keyboard to the part after the one it is in, or before it. */
function toPart(page: Element, by: 1 | -1, focusSheet: () => void) {
  const parts = PARTS.map((selector) =>
    [...page.querySelectorAll<HTMLElement>(selector)].find((part) => part.checkVisibility()),
  );
  const now = document.activeElement;
  const at = parts.findLastIndex((part) => part?.contains(now));
  for (let step = 1; step <= parts.length; step++) {
    const i = (at + by * step + parts.length * 2) % parts.length;
    const part = parts[i];
    if (!part) continue;
    if (part.id === PANEL) return focusSheet();
    const inside = part.querySelectorAll<HTMLElement>('a[href], button, input, select, textarea, [tabindex="0"]'); // prettier-ignore
    const first = part.tabIndex >= 0 ? part : [...inside].find((el) => el.tabIndex >= 0 && !el.matches(':disabled') && el.checkVisibility()); // prettier-ignore
    if (!first) continue;
    return first.focus();
  }
}

const isField = (target: EventTarget) => (target as Element).matches('input, textarea, [contenteditable="true"]'); // prettier-ignore

/** What the selected cells come to, once more than one of them holds something. */
function Selected({ grid }: { grid: GridController }) {
  const { selection } = useGridState(grid);
  const version = useSheetVersion(grid.sheet);
  const summary = useMemo(
    () => grid.sheet.summary?.(selection.ranges),
    [grid, selection.ranges, version], // eslint-disable-line react-hooks/exhaustive-deps
  );
  if (!summary || summary.count < 2) return null;
  const { numbers, days } = summary;
  const parts = [
    ...(numbers ? [['Average', numbers.average]] : []),
    ['Count', summary.count.toLocaleString()],
    ...(numbers ? [['Min', numbers.min], ['Max', numbers.max], ['Sum', numbers.sum]] : []), // prettier-ignore
    ...(days
      ? [
          ['First', days.first],
          ['Last', days.last],
        ]
      : []),
  ];
  return (
    <dl className="sc-summary" aria-label="The selected cells">
      {parts.map(([name, value]) => (
        <div key={name}>
          <dt>{name}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Whether everything is saved. What is being typed in a cell is not, until the cell takes it. */
function useSaved(grid: GridController | null, connection: ConnectionState) {
  const typed = useSyncExternalStore(
    useCallback((listener: () => void) => grid?.subscribe(listener) ?? (() => {}), [grid]),
    () => {
      const edit = grid?.state.edit;
      return !!edit && edit.text !== edit.original && edit.text !== '';
    },
  );
  const state = typed && connection === 'connected' ? 'typing' : connection;
  const pill: ConnectionState = state === 'typing' ? 'saving' : state;
  return { state: pill, word: WORDS[state], room: WORDS.typing };
}

/** Tells Claude where the person is, once a drag or a held key has come to rest. */
function Share({
  grid,
  sheet,
  workbook,
}: {
  grid: GridController;
  sheet: string;
  workbook: WorkbookSource;
}) {
  // prettier-ignore
  const { selection } = useGridState(grid);
  useEffect(() => {
    const timer = setTimeout(() => workbook.share({ sheet, ranges: selection.ranges, cell: selection.active }), 150); // prettier-ignore
    return () => clearTimeout(timer);
  }, [workbook, sheet, selection]);
  return null;
}

/** A chart over the cells of a sheet. Any change to the workbook is one to each of its sheets. */
function FloatingChart(props: {
  float: Float;
  grid: GridController;
  charts: ChartSource;
  onEdit: () => void;
  onComment?: (toClaude: boolean) => void;
  onRemove: () => void;
  /** Another one was put beside it. */
  onDuplicate: (id: string) => void;
  say: (words: string, failed: boolean) => void;
}) {
  const { float, grid, charts, onEdit, onComment, onRemove, onDuplicate, say } = props;
  const copy = async () => {
    const copied = grid.copyFloat(float);
    if (!copied) return;
    if (await writeCells(copied)) say('Copied.', false);
    else say('The browser does not let the page use the clipboard here. Use the keys for copy.', true); // prettier-ignore
  };
  const duplicate = () => {
    const file = grid.sheet.floatFile?.(float.id);
    const { row, col } = float.cell;
    const id = file ? grid.pasteFloat(file, { row: row + 1, col: col + 1 }) : null;
    if (id) onDuplicate(id);
  };
  const version = useSheetVersion(grid.sheet);
  return (
    <ChartCard
      source={charts}
      version={version}
      chart={float.id}
      label={float.label}
      say={say}
      {...(grid.sheet.floatFile && { onCopy: () => void copy() })}
      {...(!grid.readOnly && grid.sheet.floatFile && { onDuplicate: duplicate })}
      {...(!grid.readOnly && { onRemove, onComment, ...(float.chart && { onEdit }) })}
    />
  );
}

/** The same for a dashboard, where no cells are in sight. */
function ShareTile(props: {
  sheet: string;
  at: { tile: TileView | null };
  workbook: WorkbookSource;
}) {
  const { sheet, at, workbook } = props;
  useEffect(() => workbook.share({ sheet, tile: at.tile?.id ?? null }), [workbook, sheet, at]);
  return null;
}
