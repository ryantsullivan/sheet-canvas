import { StrictMode, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { ToggleGroup } from 'radix-ui';
import '../src/styles/index.css';
import './gallery.css';
import light from '../tokens/color.light.json';
import base from '../tokens/base.json';
import * as icons from '../src/icons';
import { ChevronDown, MessageSquare, Monitor, PencilLine, Sparkles } from '../src/icons';
import {
  Breadcrumb,
  Button,
  Caret,
  Checkbox,
  Radio,
  ColorField,
  ClaudeStatus,
  ClaudeWorking,
  CommentHeader,
  CommentItem,
  CommentList,
  CommentText,
  Composer,
  ConnectionNotice,
  ConnectionPill,
  IconButton,
  Kbd,
  Menu,
  MenuItem,
  MenuLabel,
  MenuRadioGroup,
  MenuRadioItem,
  MenuSeparator,
  PanelToggle,
  PropertyGroup,
  PropertyRow,
  Range,
  RemoteSelection,
  FirstSteps,
  ResolvedSummary,
  offer,
  whoTalked,
  ReviewBar,
  SentToClaude,
  Select,
  SidePanel,
  SplitButton,
  Swatches,
  Switch,
  TitleField,
  StatusBarShell,
  StatusGroup,
  SuggestionCard,
  ThreadCard,
  ThreadKicker,
  ThreadQuote,
  Toolbar,
  ToolbarButton,
  ToolbarSeparator,
  Tooltip,
  TooltipProvider,
  TopBarShell,
} from '../src';
import type { PatternId } from './patterns';

const noop = () => {};
const params = new URLSearchParams(location.search);
const theme = params.get('theme');

function Section({
  id,
  title,
  note,
  children,
}: {
  id: PatternId;
  title: string;
  note: string;
  children: ReactNode;
}) {
  return (
    <section className="g-section" data-pattern={id} aria-labelledby={`g-${id}`}>
      <h2 id={`g-${id}`}>{title}</h2>
      <p>{note}</p>
      {children}
    </section>
  );
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="g-row">
      <span className="g-label">{label}</span>
      {children}
    </div>
  );
}

const colorNames = Object.keys(light.color).filter((k) => !k.startsWith('$'));
const sizes = Object.keys(base.size).filter((k) => !k.startsWith('$'));
const spaces = Object.keys(base.space).filter((k) => !k.startsWith('$'));
const iconEntries = Object.entries(icons)
  .filter(([name, value]) => name !== 'ICON_SIZE' && typeof value === 'object')
  .sort(([a], [b]) => a.localeCompare(b)) as [string, icons.LucideIcon][];

function Gallery() {
  return (
    <TooltipProvider>
      <main className="g-page">
        <header>
          <h1>Canvas design system</h1>
          <p>
            Every component and pattern the canvas plugins share, in the {theme} theme. Read
            docs/PRINCIPLES.md for when to use each.
          </p>
        </header>

        <Section id="tokens-color" title="Color roles" note="Both themes define the same roles.">
          <div className="g-swatches">
            {colorNames.map((name) => (
              <div key={name} className="g-swatch">
                <span style={{ background: `var(--color-${name})` }} aria-hidden="true" />
                <span>{name}</span>
              </div>
            ))}
          </div>
        </Section>

        <Section
          id="tokens-type"
          title="Type"
          note="Inter for the chrome, Source Serif 4 for the page at 17px, JetBrains Mono for code."
        >
          <div className="g-type">
            {sizes.map((s) => (
              <p
                key={s}
                className={s.startsWith('h') || s === 'body' ? 'g-serif' : undefined}
                style={{ fontSize: `var(--size-${s})`, fontWeight: s.startsWith('h') ? 600 : 400 }}
              >
                {s}: The quiet page keeps its reader.
              </p>
            ))}
            <p style={{ fontFamily: 'var(--font-mono)', fontSize: 'var(--size-sm)' }}>
              mono: const page = &apos;52rem&apos;;
            </p>
          </div>
        </Section>

        <Section
          id="tokens-space"
          title="Space, radius, shadow"
          note="A 4px base; radii of 4, 6 and 10px; three shadows."
        >
          <div className="g-space">
            {spaces.map((s) => (
              <div key={s}>
                <i style={{ width: `var(--space-${s})`, height: `var(--space-${s})` }} />
                {s}
              </div>
            ))}
          </div>
          <div className="g-row">
            <div className="g-boxes">
              {(['sm', 'md', 'lg'] as const).map((s) => (
                <div
                  key={s}
                  className="g-box"
                  style={{ borderRadius: `var(--radius-${s})`, boxShadow: `var(--shadow-${s})` }}
                >
                  {s}
                </div>
              ))}
            </div>
          </div>
        </Section>

        <Section
          id="buttons"
          title="Buttons"
          note="Secondary by default; one primary action at most in a view."
        >
          {(['md', 'sm'] as const).map((size) => (
            <Row key={size} label={`Button ${size}`}>
              <Button size={size} variant="primary">
                Comment
              </Button>
              <Button size={size}>Accept all</Button>
              <Button size={size} variant="ghost">
                Cancel
              </Button>
              <Button size={size} variant="danger">
                Delete thread
              </Button>
              <Button size={size} disabled>
                Unavailable
              </Button>
            </Row>
          ))}
          <Row label="IconButton">
            <IconButton label="View">
              <Monitor size={16} aria-hidden="true" />
            </IconButton>
            <IconButton label="Comments" size="sm" pressed>
              <MessageSquare size={16} aria-hidden="true" />
            </IconButton>
            <IconButton label="Ask AI" size="sm">
              <Sparkles size={16} aria-hidden="true" />
            </IconButton>
          </Row>
        </Section>

        <Section
          id="keys-and-tooltip"
          title="Key hints and tooltips"
          note="Keys are written the way this platform writes them. Tooltips name the action and its key."
        >
          <Row label="Kbd">
            <Kbd keys="Mod-K" />
            <Kbd keys="Mod-Alt-M" />
            <Kbd keys="Mod-Shift-Enter" />
          </Row>
          <div className="g-row" style={{ paddingBottom: 'var(--space-6)' }}>
            <span className="g-label">Tooltip</span>
            <Tooltip content="Bold" shortcut="Mod-B" open>
              <Button size="sm">Hover target</Button>
            </Tooltip>
          </div>
        </Section>

        <Section id="menu" title="Menu" note="Headings, radio groups, items with keys, separators.">
          <div className="g-tall">
            <Menu
              label="View"
              align="start"
              open
              trigger={
                <Button size="sm" variant="ghost">
                  View <ChevronDown size={14} aria-hidden="true" />
                </Button>
              }
            >
              <MenuLabel>Theme</MenuLabel>
              <MenuRadioGroup value="system" onValueChange={noop}>
                <MenuRadioItem value="system">Follow the system</MenuRadioItem>
                <MenuRadioItem value="light">Light</MenuRadioItem>
              </MenuRadioGroup>
              <MenuSeparator />
              <MenuItem onSelect={noop} shortcut="Mod-Alt-M" icon={<MessageSquare size={16} />}>
                Comment
              </MenuItem>
              <MenuItem onSelect={noop} disabled>
                Nothing to undo
              </MenuItem>
            </Menu>
          </div>
        </Section>

        <Section
          id="toolbar"
          title="Floating toolbar"
          note="Small square buttons, a pressed state, and the AI's action in its color at the end."
        >
          <Toolbar role="toolbar" aria-label="Format selection" style={{ width: 'max-content' }}>
            <ToolbarButton label="Bold" shortcut="Mod-B" pressed onClick={noop}>
              <icons.Bold size={16} aria-hidden="true" />
            </ToolbarButton>
            <ToolbarButton label="Italic" shortcut="Mod-I" onClick={noop}>
              <icons.Italic size={16} aria-hidden="true" />
            </ToolbarButton>
            <ToolbarButton label="Link" shortcut="Mod-K" onClick={noop}>
              <icons.Link size={16} aria-hidden="true" />
            </ToolbarButton>
            <ToolbarSeparator />
            <ToolbarButton label="Comment" wide onClick={noop}>
              <MessageSquare size={15} aria-hidden="true" />
              <span>Comment</span>
            </ToolbarButton>
            <ToolbarButton label="Ask AI" wide tone="claude" onClick={noop}>
              <Sparkles size={15} aria-hidden="true" />
              <span>Ask AI</span>
            </ToolbarButton>
          </Toolbar>
        </Section>

        <Section
          id="icons"
          title="Icons"
          note="Lucide, one stroke weight. Import from @canvas/design/icons only."
        >
          <div className="g-icons">
            {iconEntries.map(([name, Icon]) => (
              <div key={name}>
                <Icon size={16} aria-hidden="true" />
                {name}
              </div>
            ))}
          </div>
        </Section>

        <Section
          id="presence"
          title="Presence"
          note="Carets carry a name. The AI's has its color; the passage the AI works on gets a soft wash."
        >
          <div className="g-sheet">
            <p>
              The launch moves to spring
              <Caret name="Ada" color="#2f6f4f" /> so the team can finish testing.{' '}
              <RemoteSelection color="#2f6f4f">Every customer hears first.</RemoteSelection>
            </p>
            <p>
              <ClaudeWorking>We will write to every customer</ClaudeWorking>
              <Caret name="AI" kind="claude" /> before the change, and <Caret name="You" />
              answer questions in the thread.
            </p>
          </div>
        </Section>

        <Section
          id="top-bar"
          title="Top bar"
          note="A breadcrumb on the left; review controls, the connection and the view menu on the right."
        >
          <div className="g-stage">
            <TopBarShell
              start={
                <Breadcrumb label="Document" homeLabel="Documents" current="plans / launch.md" />
              }
              actions={
                <>
                  <ConnectionPill state="connected">Saved</ConnectionPill>
                  <IconButton label="View" size="sm">
                    <Monitor size={16} aria-hidden="true" />
                  </IconButton>
                </>
              }
            />
          </div>
        </Section>

        <Section
          id="connection"
          title="Connection"
          note="A dot and a word, then a notice when the link drops and when it returns."
        >
          <Row label="ConnectionPill">
            <ConnectionPill state="connected">Saved</ConnectionPill>
            <ConnectionPill state="saving">Saving</ConnectionPill>
            <ConnectionPill state="connecting">Connecting</ConnectionPill>
            <ConnectionPill state="offline">Offline, edits kept here</ConnectionPill>
          </Row>
          <Row label="ConnectionNotice">
            <ConnectionNotice tone="offline">
              The canvas has stopped. Your document stays here, and is saved once it is back.
            </ConnectionNotice>
          </Row>
          <Row label="">
            <ConnectionNotice tone="back">Back online. Your changes are saved.</ConnectionNotice>
          </Row>
        </Section>

        <Section
          id="status-bar"
          title="Status bar"
          note="What the AI is doing on the left, counts on the right. Empty while the AI is idle."
        >
          <div className="g-stage">
            <StatusBarShell>
              <ClaudeStatus status="Reading the plan" />
              <StatusGroup>
                <button type="button" className="dc-status-counts">
                  <span>412 words</span>
                  <span>2,380 characters</span>
                  <span>2 min read</span>
                </button>
              </StatusGroup>
            </StatusBarShell>
          </div>
          <div className="g-stage" style={{ marginTop: 'var(--space-3)' }}>
            <StatusBarShell>
              <ClaudeStatus />
              <StatusGroup>
                <button type="button" className="dc-status-counts">
                  <span className="dc-status-scope">Selection</span>
                  <span>12 words</span>
                </button>
              </StatusGroup>
            </StatusBarShell>
          </div>
        </Section>

        <Section
          id="suggestion-card"
          title="Suggestion card"
          note="Nothing changes until the person accepts. The AI's cards are marked in its color."
        >
          <div className="g-cards">
            <SuggestionCard
              style={{ position: 'relative' }}
              author="AI"
              claude
              active
              reason="A month is clearer than a season."
              deleted="spring"
              inserted="April"
              summary="Replace “spring” with “April”"
              acceptShortcut="Mod-Alt-Enter"
              rejectShortcut="Mod-Alt-Backspace"
              onAccept={noop}
              onReject={noop}
            />
            <SuggestionCard
              style={{ position: 'relative' }}
              author="Ada"
              inserted="and every partner"
              summary="Add “and every partner”"
              onAccept={noop}
              onReject={noop}
            />
            <SuggestionCard
              style={{ position: 'relative' }}
              author="AI"
              claude
              place="Regions, page 2"
              reason="Months are easier to compare on a line."
              changes={[
                { place: 'Sales by month', says: 'The bars become a line.' },
                { place: 'Title', deleted: 'Sales', inserted: 'Sales by month' },
              ]}
              blocked="The chart was changed since."
              summary="Show the months as a line"
              onAccept={noop}
              onReject={noop}
            />
          </div>
        </Section>

        <Section
          id="review-bar"
          title="Review bar"
          note="Floats over the bottom of the page while suggestions are open."
        >
          <div className="g-stage" style={{ height: '6rem' }}>
            <ReviewBar count="3 suggestions" onPrevious={noop} onNext={noop}>
              <Button size="sm">
                Accept all <ChevronDown size={14} aria-hidden="true" />
              </Button>
              <Button size="sm" variant="ghost">
                Reject all <ChevronDown size={14} aria-hidden="true" />
              </Button>
            </ReviewBar>
          </div>
        </Section>

        <Section
          id="review-controls"
          title="Review controls"
          note="Class contract only: review state, how the AI edits, and the editing mode switch."
        >
          <div className="dc-review-controls">
            <Button size="sm" variant="ghost" className="dc-review-state" data-state="in-review">
              <span className="dc-review-state-dot" aria-hidden="true" />
              In review
              <ChevronDown size={14} aria-hidden="true" />
            </Button>
            <Button size="sm" variant="ghost" className="dc-claude-mode">
              <span className="dc-claude-mode-dot" aria-hidden="true" />
              AI: Suggest
              <ChevronDown size={14} aria-hidden="true" />
            </Button>
            <ToggleGroup.Root
              type="single"
              className="dc-mode-switch"
              aria-label="Editing mode"
              value="suggesting"
            >
              <ToggleGroup.Item value="editing" className="dc-mode-item">
                Editing
              </ToggleGroup.Item>
              <ToggleGroup.Item value="suggesting" className="dc-mode-item">
                <PencilLine size={14} aria-hidden="true" />
                Suggesting
              </ToggleGroup.Item>
            </ToggleGroup.Root>
          </div>
        </Section>

        <Section
          id="thread-card"
          title="Comment threads"
          note="A thread, a question for the AI being written, and a resolved thread folded to a line."
        >
          <div className="g-cards">
            <ThreadCard active aria-label="Comment on “The launch moves to spring”">
              <ThreadQuote>The launch moves to spring</ThreadQuote>
              <CommentList>
                <CommentItem kind="person">
                  <CommentHeader
                    name="Ada"
                    kind="person"
                    dateTime="2026-12-01T10:00:00Z"
                    time="5 min ago"
                    actions={
                      <IconButton label="Resolve" size="sm">
                        <icons.Check size={16} aria-hidden="true" />
                      </IconButton>
                    }
                  />
                  <CommentText>
                    <p>
                      Can we name the month? <span className="dc-mention">@ai</span>
                    </p>
                  </CommentText>
                  <SentToClaude />
                </CommentItem>
                <CommentItem kind="claude">
                  <CommentHeader
                    name="AI"
                    kind="claude"
                    dateTime="2026-12-01T10:01:00Z"
                    time="Just now"
                  />
                  <CommentText>
                    <p>April fits the testing plan. I left a suggestion on the sentence.</p>
                  </CommentText>
                </CommentItem>
              </CommentList>
              <Composer
                compact
                label="Reply"
                placeholder="Reply"
                submitLabel="Reply"
                onSubmit={noop}
                onCancel={noop}
              />
            </ThreadCard>
            <ThreadCard claude aria-label="Question for the AI">
              <ThreadKicker />
              <ThreadQuote>We will write to every customer</ThreadQuote>
              <Composer
                label="Question for the AI"
                placeholder="What would you like the AI to look at?"
                submitLabel="Ask AI"
                toClaude
                onSubmit={noop}
                onCancel={noop}
              />
            </ThreadCard>
            <ThreadCard status="resolved" collapsed aria-label="Resolved comment">
              <ResolvedSummary onExpand={noop} onReopen={noop}>
                Resolved, with {whoTalked(['Ada', 'AI', 'Ada'])}
              </ResolvedSummary>
            </ThreadCard>
            <ThreadCard detached aria-label="Detached comment">
              <ThreadQuote>A sentence that was removed</ThreadQuote>
              <CommentList>
                <CommentItem kind="person">
                  <CommentHeader
                    name="Ben"
                    kind="person"
                    dateTime="2026-11-30T09:00:00Z"
                    time="Nov 30"
                  />
                  <CommentText>
                    <p>Is this still true?</p>
                  </CommentText>
                </CommentItem>
              </CommentList>
            </ThreadCard>
          </div>
        </Section>

        <Section
          id="side-panel"
          title="Side panel"
          note="On narrow screens a rail becomes a panel from the right, opened from a floating button."
        >
          <div className="g-stage" style={{ height: '6rem' }}>
            <PanelToggle
              label="Comments"
              icon={<MessageSquare size={16} aria-hidden="true" />}
              count={3}
              expanded={false}
              controls="g-panel"
              onClick={noop}
            />
          </div>
          <div className="g-stage" style={{ height: '22rem', marginTop: 'var(--space-3)' }}>
            <SidePanel
              id="g-panel"
              mode="panel"
              open
              title="Comments"
              onClose={noop}
              style={{ animation: 'none' }}
            >
              <p style={{ color: 'var(--color-text-muted)' }}>
                No comments yet. Select some text and press <Kbd keys="Mod-Alt-M" /> to add one.
              </p>
            </SidePanel>
          </div>
        </Section>

        <Section
          id="controls"
          title="Controls"
          note="For a side panel. Rows with a name and a control, grouped; never the browser's own drawing."
        >
          <div style={{ width: 280 }}>
            <PropertyGroup label="Text">
              <PropertyRow label="Size">
                <Select
                  label="Size"
                  value="body"
                  options={[['body', 'Body, 14']]}
                  onChange={noop}
                />
              </PropertyRow>
              <PropertyRow label="Font">
                <Select label="Font" value="mixed" options={[['sans', 'Sans']]} onChange={noop} />
              </PropertyRow>
              <PropertyRow label="Color">
                <ColorField
                  label="Color"
                  value="accent"
                  options={[{ value: 'accent', name: 'Accent', color: '#2b5a87' }]}
                  onChange={noop}
                />
              </PropertyRow>
              <PropertyRow label="Fill">
                <ColorField label="Fill" value="mixed" options={[]} onChange={noop} />
              </PropertyRow>
            </PropertyGroup>
            <PropertyGroup label="Look">
              <Swatches
                label="Line"
                value="blue"
                options={[
                  { value: 'none', name: 'None' },
                  { value: 'blue', name: 'Blue', color: '#2b5a87' },
                  { value: 'green', name: 'Green', color: '#1d6b3f' },
                ]}
                onChange={noop}
              />
              <Checkbox checked onChange={noop}>
                Show the legend
              </Checkbox>
              <Checkbox checked={false} mixed onChange={noop}>
                Round the corners
              </Checkbox>
              <PropertyRow label="Start">
                <div className="g-row" role="radiogroup" aria-label="Start">
                  <Radio name="g-start" checked onChange={noop}>
                    On click
                  </Radio>
                  <Radio name="g-start" checked={false} onChange={noop}>
                    At once
                  </Radio>
                </div>
              </PropertyRow>
              <PropertyRow label="Shadow">
                <Switch label="Shadow" checked onChange={noop} />
              </PropertyRow>
              <PropertyRow label="Outline">
                <Switch label="Outline" checked={false} onChange={noop} />
              </PropertyRow>
              <PropertyRow label="Width">
                <Range label="Width" min={0} max={10} defaultValue={4} />
              </PropertyRow>
            </PropertyGroup>
          </div>
          <div className="g-row">
            <TitleField label="Deck" homeLabel="Decks" title="Faster claims" onRename={noop} />
            <SplitButton
              label="Present"
              icon={<icons.Play size={14} aria-hidden="true" />}
              shortcut="Mod-Enter"
              onClick={noop}
              menuLabel="More ways to present"
              groups={[]}
            />
          </div>
        </Section>

        <Section
          id="first-steps"
          title="First steps"
          note="The ways to go on, under a new file or where there is no content yet."
        >
          <FirstSteps title="What comes next?" commands={FIRST} onClose={noop} />
          <FirstSteps where="instead" title="This deck has no slides" commands={FIRST}>
            Add one here, or ask the AI in your chat for a first draft.
          </FirstSteps>
        </Section>
      </main>
    </TooltipProvider>
  );
}

const FIRST = [
  offer('slide', 'New slide', noop, { icon: <icons.Plus size={14} aria-hidden="true" /> }),
  offer('ask', 'Ask AI', noop, { icon: <icons.Sparkles size={14} aria-hidden="true" /> }),
];

/** With no theme asked for, show the light and dark galleries side by side. */
function Split() {
  return (
    <div className="g-split">
      <iframe title="Light theme" src="?theme=light" />
      <iframe title="Dark theme" src="?theme=dark" />
    </div>
  );
}

if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme;
createRoot(document.getElementById('root')!).render(
  <StrictMode>{theme ? <Gallery /> : <Split />}</StrictMode>,
);
