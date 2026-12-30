import { useState, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import '../src/styles/index.css';
import {
  Button,
  CanvasShell,
  Checkbox,
  ColorField,
  CommentHeader,
  CommentItem,
  CommentList,
  CommentText,
  CommandDropdown,
  Composer,
  ConnectionPill,
  PropertyRow,
  QuestionStatus,
  ResolvedSummary,
  ReviewBar,
  Select,
  SentToClaude,
  SidePanel,
  SplitButton,
  SuggestionCard,
  Switch,
  ThreadCard,
  ThreadKicker,
  ThreadQuote,
  TitleField,
  TooltipProvider,
  offer,
  IconButton,
} from '../src';
import { Check, MoreHorizontal } from '../src/icons';

/** For the tests: controls that keep what is chosen. */
function Page() {
  const [title, setTitle] = useState('Faster claims');
  const [size, setSize] = useState('mixed');
  const [color, setColor] = useState('blue');
  const [legend, setLegend] = useState(false);
  const [shadow, setShadow] = useState(false);
  const [ran, setRan] = useState('nothing');
  const [steps, setSteps] = useState(1);
  const off = location.search === '?off';
  return (
    <TooltipProvider>
      <TitleField label="Deck" homeLabel="Decks" title={title} onRename={setTitle} />
      <main style={{ width: 280, padding: 40 }}>
        <PropertyRow label="Size">
          <Select
            label="Size"
            value={size}
            options={[
              ['small', 'Small'],
              ['large', 'Large'],
            ]}
            onChange={setSize}
          />
        </PropertyRow>
        <PropertyRow label="Color">
          <ColorField
            label="Color"
            disabled={off}
            value={color}
            options={[
              { value: 'layout', name: 'Set by the layout' },
              { value: 'blue', name: 'Blue', color: '#2b5a87' },
              { value: 'green', name: 'Green', color: '#1d6b3f' },
            ]}
            now="#8a5a2b"
            other
            onChange={setColor}
          />
        </PropertyRow>
        <Checkbox checked={legend} onChange={setLegend}>
          Legend
        </Checkbox>
        <Switch label="Shadow" checked={shadow} onChange={setShadow} />
        <Switch label="Differs" checked mixed onChange={() => {}} />
        <SplitButton
          label="Present"
          disabled={off}
          onClick={() => setRan('present')}
          menuLabel="More ways to present"
          groups={[[offer('start', 'From the start', () => setRan('start'))]]}
        />
        <IconButton label="Undo" disabled={steps === 0} onClick={() => setSteps((n) => n - 1)}>
          U
        </IconButton>
        <Button disabled={steps !== 0} onClick={() => setSteps((n) => n + 1)}>
          Redo
        </Button>
        <p role="status">
          {title}, {size}, {color}, {String(legend)}, {String(shadow)}, {ran}
        </p>
      </main>
    </TooltipProvider>
  );
}

/** For the tests: two panels over the content, as in a narrow window. */
function Panels() {
  const [open, setOpen] = useState('');
  const [words, setWords] = useState('none');
  const [pressed, setPressed] = useState(0);
  const panel = (name: string, side: ReactNode) => (
    <SidePanel
      id={name}
      mode="panel"
      title={name}
      open={open === name}
      onClose={() => setOpen((now) => (now === name ? '' : now))}
    >
      {side}
    </SidePanel>
  );
  const button = (name: string) => (
    <Button aria-controls={name} onClick={() => setOpen((now) => (now === name ? '' : name))}>
      {`Show ${name}`}
    </Button>
  );
  return (
    <TooltipProvider>
      <main style={{ width: 280, padding: 40 }}>
        {button('Details')}
        {button('Slides')}
        <Button onClick={() => setPressed((n) => n + 1)}>Beside</Button>
        <div tabIndex={0} aria-label="Content" role="application" />
        <p role="status">
          {words}, {pressed}
        </p>
      </main>
      <ReviewBar count="3 suggestions" onPrevious={() => {}} onNext={() => {}}>
        <Button size="sm">Accept all</Button>
        <Button size="sm">Reject all</Button>
      </ReviewBar>
      {panel(
        'Details',
        <>
          <input className="dc-field" aria-label="Alt" onBlur={(e) => setWords(e.target.value)} />
          <CommandDropdown
            trigger={<Button>More</Button>}
            groups={[[offer('one', 'One', () => {})]]}
          />
          <Button onKeyDown={(e) => e.key === 'Escape' && e.preventDefault()}>Uses Escape</Button>
        </>,
      )}
      {panel('Slides', <p>Slides</p>)}
    </TooltipProvider>
  );
}

/** For the tests: words that are being typed when the page closes, and the bar for suggestions. */
function Leaving() {
  const [kept] = useState(() => sessionStorage.getItem('kept') ?? 'nothing');
  const [offline, setOffline] = useState(false);
  return (
    <TooltipProvider>
      <CanvasShell offline={offline}>
        <main id="dc-page">
          <Button onClick={() => setOffline(true)}>Stop the engine</Button>
          <p role="status">{kept}</p>
          <input
            className="dc-field"
            aria-label="Title"
            onBlur={(e) => sessionStorage.setItem('kept', e.target.value)}
          />
          <Composer
            label="Comment"
            placeholder=""
            submitLabel="Comment"
            onSubmit={() => {}}
            onCancel={() => {}}
          />
        </main>
        <ReviewBar count="3 suggestions" onPrevious={() => {}} onNext={() => {}}>
          <Button variant="ghost">Compare</Button>
          <Button variant="primary">Accept all</Button>
          <Button variant="ghost">Reject all</Button>
        </ReviewBar>
      </CanvasShell>
    </TooltipProvider>
  );
}

/** For the tests: threads that move between two lists as they are resolved, and the pill beside them. */
function Threads() {
  const [open, setOpen] = useState(['one', 'two']);
  const [saving, setSaving] = useState(false);
  const [title, setTitle] = useState('Faster claims');
  const threads = ['one', 'two', 'three'];
  const card = (id: string) => (
    <li key={id}>
      <ThreadCard data-thread={id} status={open.includes(id) ? 'open' : 'resolved'} aria-label={id}>
        {open.includes(id) ? (
          <>
            <Button onClick={() => setOpen((all) => all.filter((t) => t !== id))}>Resolve</Button>
            <Composer
              label={`Reply to ${id}`}
              onLeave={id === 'two' ? () => document.getElementById('save')!.focus() : undefined}
              placeholder="Reply"
              submitLabel="Reply"
              choice={
                id === 'two' && (
                  <label>
                    <input type="checkbox" /> Send to the AI
                  </label>
                )
              }
              compact
              onSubmit={() => {}}
              onCancel={() => {}}
            />
          </>
        ) : (
          <Button onClick={() => setOpen((all) => [...all, id])}>Reopen</Button>
        )}
      </ThreadCard>
    </li>
  );
  const hides = location.search === '?threads-hide';
  return (
    <TooltipProvider>
      <CanvasShell>
        <TitleField label="Deck" homeLabel="Decks" title={title} onRename={setTitle} />
        <ConnectionPill state={saving ? 'saving' : 'connected'}>
          {saving ? 'Saving' : 'Saved'}
        </ConnectionPill>
        <Button id="save" onClick={() => setSaving(!saving)}>
          Save
        </Button>
        <main id="dc-page">
          <ul aria-label="Open">{threads.filter((t) => open.includes(t)).map(card)}</ul>
          {!hides && (
            <ul aria-label="Resolved">{threads.filter((t) => !open.includes(t)).map(card)}</ul>
          )}
          <QuestionStatus state="away" />
        </main>
      </CanvasShell>
    </TooltipProvider>
  );
}

/** For the tests: the box for an answer, whose buttons show only while it is in use. */
function Answer() {
  return (
    <>
      <Composer
        compact
        label="Answer"
        placeholder="Answer"
        submitLabel="Send"
        onSubmit={() => {}}
        onCancel={() => {}}
      />
      <Button>After</Button>
    </>
  );
}

/** For the tests: a comment that the page keeps, so nothing is lost with it. */
const stored = (
  <Composer
    stored
    label="Stored"
    placeholder="Kept by the page"
    submitLabel="Send"
    onSubmit={() => {}}
    onCancel={() => {}}
  />
);

/** For the tests: every card of a rail, with long words, in a rail as wide as the page is. */
function RailCards() {
  const nothing = () => {};
  const long = 'quarterly-revenue-by-region-and-product-line.example/2026';
  const comment = (name: string, kind: 'person' | 'claude') => (
    <CommentItem kind={kind}>
      <CommentHeader
        name={name}
        kind={kind}
        dateTime="2026-12-01T10:00:00Z"
        time="December 1, 10:00 AM, edited"
        actions={
          <>
            <IconButton label="Resolve" size="sm">
              <Check size={16} aria-hidden="true" />
            </IconButton>
            <IconButton label="More" size="sm">
              <MoreHorizontal size={16} aria-hidden="true" />
            </IconButton>
          </>
        }
      />
      <CommentText>
        <p>
          See {long} and <code>{long}</code>
        </p>
      </CommentText>
      <SentToClaude kept />
    </CommentItem>
  );
  const composer = (label: string, submitLabel: string, choice?: ReactNode) => (
    <Composer
      label={label}
      placeholder="Ask a question or describe a change"
      submitLabel={submitLabel}
      choice={choice}
      onSubmit={nothing}
      onCancel={nothing}
    />
  );
  return (
    <TooltipProvider>
      <main style={{ display: 'grid', gridTemplateColumns: 'minmax(0, 1fr)', gap: 8 }}>
        <ThreadCard aria-label="New comment">
          <ThreadQuote>{long}</ThreadQuote>
          {composer('Comment', 'Comment')}
        </ThreadCard>
        <ThreadCard claude aria-label="New question">
          <ThreadKicker />
          {composer('Question', 'Ask AI')}
          <QuestionStatus state="away" />
        </ThreadCard>
        <ThreadCard aria-label="Thread">
          <CommentList>
            {comment('Alexandria Featherstonehaugh', 'person')}
            {comment('AI', 'claude')}
          </CommentList>
          {composer(
            'Reply',
            'Reply',
            <label>
              <input type="checkbox" /> Send to the AI
            </label>,
          )}
        </ThreadCard>
        <ThreadCard status="resolved" collapsed aria-label="Resolved">
          <ResolvedSummary onExpand={nothing} onReopen={nothing}>
            Resolved, with Alexandria Featherstonehaugh and 2 more
          </ResolvedSummary>
        </ThreadCard>
        <SuggestionCard
          style={{ position: 'static' }}
          author="Alexandria Featherstonehaugh"
          place={long}
          reason={`The figure comes from ${long}`}
          deleted={long}
          inserted={long}
          changes={[{ place: long, says: long, deleted: long, inserted: long }]}
          blocked={`${long} was changed since.`}
          summary="Replace the source"
          onAccept={nothing}
          onReject={nothing}
        />
      </main>
    </TooltipProvider>
  );
}

const pages: Record<string, ReactNode> = {
  '?stored': stored,
  '?answer': <Answer />,
  '?threads': <Threads />,
  '?threads-hide': <Threads />,
  '?rail': <RailCards />,
  '?panels': <Panels />,
  '?leaving': <Leaving />,
};
const shown = pages[location.search] ?? <Page />;
createRoot(document.getElementById('root')!).render(shown);
