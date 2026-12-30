import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '../src/styles/index.css';
import {
  BarOwn,
  CanvasBar,
  CanvasShell,
  REVIEW_KEYS,
  TitleField,
  TooltipProvider,
  keepTheme,
  offer,
  reviewCommands,
  useCommandKeys,
  type ClaudeMode,
  type Command,
  type ReviewState,
} from '../src';
import { ListTree, Shapes, Sparkles, Table } from '../src/icons';

const asked = new URLSearchParams(location.search);

/** The bar with everything a canvas can have, for the tests. `?plain` has only what each one must have. */
function Page() {
  const [title, setTitle] = useState(asked.get('title') ?? 'Faster claims');
  const [mode, setMode] = useState<ClaudeMode>('auto');
  const [state, setState] = useState<ReviewState>('draft');
  const [open, setOpen] = useState(false);
  const [storyline, setStoryline] = useState(false);
  const [ran, setRan] = useState('nothing');
  const plain = asked.has('plain');
  const command = (id: string, name: string, keys = '', more: Partial<Command> = {}): Command => ({
    ...offer(id, name, () => setRan(id)),
    group: 'Edit',
    keys,
    ...more,
  });
  const undo = command('undo', 'Undo', 'Mod-Z');
  const redo = command('redo', 'Redo', 'Mod-Shift-Z', { enabled: false });
  const ask = command('ask', 'Ask AI', 'Alt-A', { icon: <Sparkles size={16} /> });
  const undoClaude = command('claude.undo', 'Undo the AI’s last change', 'Alt-Z');
  const own = command('storyline', 'Storyline', 'Alt-S', {
    icon: <ListTree size={16} />,
    checked: storyline,
    run: () => setStoryline(!storyline),
  });
  const present = [
    command('present', 'From this slide', 'Mod-Enter'),
    command('start', 'From the start'),
  ];
  const through = reviewCommands({
    enabled: true,
    next: () => setRan('next'),
    previous: () => setRan('previous'),
    accept: () => setRan('accept'),
    reject: () => setRan('reject'),
  });
  const toggle = command('review', 'Suggestions and comments', REVIEW_KEYS.open, {
    run: () => setOpen(!open),
  });
  useCommandKeys([undo, redo, ask, undoClaude, own, toggle, ...present, ...through]);
  return (
    <TooltipProvider>
      <CanvasShell>
        <CanvasBar
          title={
            <TitleField label="Deck" homeLabel="All files" title={title} onRename={setTitle} />
          }
          insert={{
            groups: [
              [
                command('table', 'Table', '', { icon: <Table size={16} /> }),
                command('shape', 'Shape', '', { icon: <Shapes size={16} /> }),
              ],
            ],
          }}
          undo={undo}
          redo={redo}
          {...(!plain && { own: { show: <BarOwn command={own} />, entries: [[own]] }, present })}
          claude={{
            ask,
            undo: undoClaude,
            ...(!plain && {
              mode: {
                value: mode,
                onChange: setMode,
                says: {
                  auto: 'Suggests once a slide has content, and writes directly before that.',
                  suggest: 'Every change waits for you.',
                  direct: 'Changes the deck at once. You can undo each change.',
                },
              },
            }),
            hears: { listening: !asked.has('deaf') },
          }}
          review={{
            suggestions: plain ? 0 : 2,
            comments: plain ? 0 : 1,
            open,
            panel: 'review',
            toggle,
            groups: [through],
            ...(!plain && { state: { value: state, onChange: setState } }),
          }}
          view={[[command('zoom', 'Zoom to fit', '', {})]]}
          commandMenu={command('menu', 'Command menu', 'Mod-K')}
          shortcuts={command('keys', 'Keyboard shortcuts', 'Mod-/')}
          exports={{ groups: [[command('pptx', 'PowerPoint (.pptx)')]] }}
          saved={{ state: 'connected', word: 'Saved' }}
        />
        <main id="dc-page" style={{ padding: 40 }}>
          {open && <section id="review">Two suggestions and a comment.</section>}
          <p role="status">
            {title}, {mode}, {state}, {String(storyline)}, {ran}
          </p>
        </main>
      </CanvasShell>
    </TooltipProvider>
  );
}

keepTheme();
createRoot(document.getElementById('root')!).render(<Page />);
