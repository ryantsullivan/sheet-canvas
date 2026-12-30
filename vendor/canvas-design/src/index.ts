// @canvas/design: the look and feel shared by the canvas plugins. No editor, no Yjs: plain props in,
// markup with the `dc-` class contract out. Styles come from '@canvas/design/styles.css' and icons
// from '@canvas/design/icons'.
export {
  Button,
  IconButton,
  LabelButton,
  Kbd,
  Tooltip,
  TooltipProvider,
  formatKeys,
  type ButtonProps,
  type IconButtonProps,
  type LabelButtonProps,
} from './components/Button';
export {
  Menu,
  MenuItem,
  MenuLabel,
  MenuRadioGroup,
  MenuRadioItem,
  MenuSeparator,
} from './components/Menu';
export { ContextMenu, LONG_PRESS_ROOM, browserMenu, type Opening } from './components/ContextMenu';
export { PageMenu } from './components/PageMenu';
export { CommandDropdown } from './components/CommandDropdown';
export { MenuPictures } from './components/MenuPictures';
export {
  AI,
  AI_COMMANDS,
  AI_TAG,
  THE_AI,
  THE_AI_FIRST,
  aiName,
  aiTags,
  asksAi,
  authorName,
} from './ai';
export { CommandItems, type MenuEntry } from './components/CommandItems';
export { pickedIn } from './components/picked';
export {
  commandFor,
  offer,
  pressesKeys,
  sendsWords,
  typesIn,
  useCommandKeys,
  type Command,
} from './commands';
export {
  BarInsert,
  BarOwn,
  CanvasBar,
  REVIEW_KEYS,
  reviewCommands,
  reviewStateName,
  useThemeCommands,
  type BarClaude,
  type BarReview,
  type CanvasBarProps,
  type ClaudeMode,
  type ReviewState,
} from './patterns/CanvasBar';
export { keepTheme, printsLight, setTheme, shownTheme, useTheme, type ThemeChoice } from './theme';
export { afterPress } from './components/press';
export { TextArea, placeAfter } from './components/TextArea';
export {
  Checkbox,
  Radio,
  ColorField,
  PropertyGroup,
  PropertyRow,
  Range,
  Select,
  SplitButton,
  Swatches,
  Switch,
  focusChosen,
  type Swatch,
} from './components/Controls';
export {
  ExportCard,
  readExport,
  useExport,
  type ExportLook,
  type ExportPhase,
  type ExportedFile,
  type Exporting,
} from './patterns/Export';
export { FilesHome, type FilesHomeProps } from './patterns/FilesHome';
export type { Ask, AskedFile, Asking } from './patterns/AskClaude';
export { CopyForClaude } from './patterns/FileCard';
export type { FilePart, PartLook, Placing, Usage, UsedBy, UsedPlace } from './patterns/links';
export type { Brings, DeletedFile, FileAct, FileKind, HomeFile } from './patterns/homeFiles';
export { useAllFiles } from './patterns/allFiles';
export { brought, justMade } from './patterns/brought';
export { begun, FirstVersion } from './patterns/FirstVersion';
export { Halfway, type Given, type GivenFile, type GivingFiles } from './patterns/given';
export {
  projectFiles,
  type FileFinder,
  type FindInside,
  type Found,
  type FoundFile,
  type FoundPlace,
} from './patterns/finder';
export { pointOut, pointOutWords, takeFound, takePlace } from './patterns/place';
export { FirstSteps } from './patterns/FirstSteps';
export { TitleField } from './patterns/TitleField';
export { CommandMenu } from './patterns/CommandMenu';
export { matching } from './matching';
export { ShortcutSheet } from './patterns/ShortcutSheet';
export {
  Toolbar,
  ToolbarButton,
  ToolbarSeparator,
  type ToolbarButtonProps,
} from './components/Toolbar';
export { placeToolbar, useToolbarPlace, type Box } from './components/placement';

export {
  Caret,
  ClaudeStatus,
  ClaudeWorking,
  RemoteSelection,
  caretColors,
  caretElement,
  placeCaretLabels,
  type AuthorKind,
  type CaretOwner,
} from './patterns/presence';
export {
  ChangePreview,
  ReviewBar,
  SuggestionCard,
  clipChange,
  type ReviewBarProps,
  type SuggestedChange,
  type SuggestionCardProps,
} from './patterns/suggestions';
export {
  ASK_CLAUDE,
  Avatar,
  CommentHeader,
  CommentItem,
  CommentList,
  CommentText,
  QuestionStatus,
  ResolvedSummary,
  SentToClaude,
  ThreadCard,
  ThreadKicker,
  ThreadQuote,
  whoTalked,
  type ThreadCardProps,
} from './patterns/comments';
export { LiveBlock, type LiveBlockRef } from './patterns/LiveBlock';
export { EmbeddedVideo, type EmbedFile, type EmbedVideo } from './patterns/EmbeddedVideo';
export { Composer, type ComposerProps } from './patterns/Composer';
export {
  Breadcrumb,
  CanvasBody,
  CanvasShell,
  ConnectionNotice,
  ConnectionNoticeSlot,
  ConnectionPill,
  PanelToggle,
  Rail,
  RailLayer,
  SidePanel,
  StatusBarShell,
  StatusGroup,
  TopBarShell,
  type CanvasShellProps,
  type ConnectionState,
  type SidePanelProps,
} from './patterns/chrome';
export {
  NO_CLIPBOARD,
  fromClipboard,
  packed,
  toClipboard,
  unpacked,
  useClipboardKeys,
  type Carries,
} from './clipboard';
