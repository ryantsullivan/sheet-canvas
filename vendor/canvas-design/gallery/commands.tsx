import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '../src/styles/index.css';
import {
  Button,
  CommandDropdown,
  CommandMenu,
  ContextMenu,
  LabelButton,
  Menu,
  MenuItem,
  PageMenu,
  ShortcutSheet,
  TooltipProvider,
  browserMenu,
  offer,
  useCommandKeys,
  type Command,
} from '../src';
import { Copy, Eye, Trash2, Undo2 } from '../src/icons';

/** For the tests: right-click menus and keys at work on one list of commands. */
function Page() {
  const [ran, setRan] = useState('nothing');
  const [sheet, setSheet] = useState(false);
  const [all, setAll] = useState(false);
  const [grid, setGrid] = useState(true);
  const [shape, setShape] = useState('');
  const run = (what: string) => () => setRan(what);
  const undo: Command = {
    id: 'undo',
    title: 'Undo',
    group: 'Edit',
    keys: 'Mod-Z',
    icon: <Undo2 size={16} aria-hidden="true" />,
    enabled: true,
    run: run('undo'),
  };
  const copy: Command = {
    id: 'copy',
    title: 'Copy',
    group: 'Edit',
    keys: 'Alt-C',
    icon: <Copy size={16} aria-hidden="true" />,
    enabled: true,
    run: run('copy'),
  };
  const keys: Command = {
    id: 'keys',
    title: 'Keyboard shortcuts',
    group: 'View',
    keys: 'Mod-/',
    enabled: true,
    run: () => setSheet(true),
  };
  const guides: Command = {
    id: 'grid',
    title: 'Show the grid',
    group: 'View',
    keys: '',
    checked: grid,
    enabled: true,
    run: () => setGrid(!grid),
  };
  const menu: Command = {
    id: 'commands',
    title: 'Command menu',
    group: 'View',
    keys: 'Mod-K',
    enabled: true,
    run: () => setAll(true),
  };
  const redo: Command = { ...undo, id: 'redo', title: 'Redo', keys: 'Mod-Shift-Z', enabled: false };
  const commands = [undo, redo, copy, keys, guides, menu];
  useCommandKeys(commands);
  return (
    <TooltipProvider>
      <PageMenu groups={[[undo], [guides, keys]]}>
        <main style={{ padding: 40, minHeight: 600 }}>
          <Button onClick={run('pressed')}>Press</Button>
          <h1>Commands</h1>
          <ContextMenu
            label="This item"
            groups={[
              [copy],
              [
                {
                  id: 'order',
                  title: 'Order',
                  within: [[offer('front', 'To the front', run('front'))]],
                },
              ],
              [
                offer('delete', 'Delete', run('delete'), {
                  icon: <Trash2 size={16} aria-hidden="true" />,
                }),
                offer('paste', 'Paste', run('paste'), { enabled: false }),
              ],
            ]}
          >
            <div style={{ padding: 20, border: '1px solid', width: 320 }}>
              <Button>An item</Button>
              <input aria-label="Name of the item" {...browserMenu} />
            </div>
          </ContextMenu>
          <ContextMenu
            label={`Shape ${shape}`}
            groups={[[offer('fill', `Fill ${shape}`, run(`fill ${shape}`))]]}
            onOpen={({ target, byKeys }) => {
              setShape(target.closest('[data-shape]')?.getAttribute('data-shape') ?? 'none');
              if (byKeys) return { x: 500, y: 300 };
            }}
          >
            <svg width="200" height="60" role="group" aria-label="Shapes">
              <g data-shape="one" tabIndex={0} role="img" aria-label="Shape one">
                <rect width="60" height="60" />
              </g>
              <g data-shape="two" role="img" aria-label="Shape two">
                <rect x="100" width="60" height="60" />
              </g>
            </svg>
          </ContextMenu>
          <div
            data-testid="drawing"
            style={{ height: 40, border: '1px solid' }}
            ref={(el) => {
              const seen = ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'click'];
              const add = (e: Event) => (el!.dataset.seen = `${el!.dataset.seen ?? ''}${e.type} `);
              for (const type of seen) el?.addEventListener(type, add);
              return () => {
                for (const type of seen) el?.removeEventListener(type, add);
              };
            }}
          />
          <div
            data-canvas-keys
            data-testid="catches"
            contentEditable
            suppressContentEditableWarning
          />
          <ContextMenu label="Never" groups={[]} disabled>
            <p data-testid="off">Its menu is off</p>
          </ContextMenu>
          <Menu label="Help" trigger={<Button>Help</Button>}>
            <MenuItem onSelect={keys.run}>Every key</MenuItem>
          </Menu>
          <CommandDropdown
            trigger={
              <LabelButton label="View" icon={<Eye size={16} aria-hidden="true" />} iconOnly />
            }
            groups={[[guides, keys], [{ id: 'shape', title: 'Shape', within: [[copy]] }]]}
          />
          <input type="range" aria-label="A slider" />
          <p>
            Some words and <a href="#there">a link</a>
          </p>
          <input aria-label="A field" />
          <p role="status">Ran {ran}</p>
        </main>
        {/* Inside the menu of the page, as a canvas has them. */}
        <CommandMenu
          commands={commands}
          more={[offer('kind.pie', 'Pie chart', run('pie'))]}
          open={all}
          onOpenChange={setAll}
          otherwise={(typed) =>
            typed.startsWith('nothing')
              ? null
              : offer('ask', `Ask AI: “${typed}”`, () => setRan(`ask ${typed}`))
          }
        />
        <ShortcutSheet
          commands={commands}
          more={[['On the page', [['Let go', 'Escape']]]]}
          typed={[['As you type', [['Divider', '---']]]]}
          open={sheet}
          onOpenChange={setSheet}
        />
      </PageMenu>
    </TooltipProvider>
  );
}

createRoot(document.getElementById('root')!).render(<Page />);
