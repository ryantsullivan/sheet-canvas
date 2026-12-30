import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '../src/styles/index.css';
import {
  Button,
  CommandDropdown,
  ExportCard,
  LabelButton,
  MenuPictures,
  SidePanel,
  TooltipProvider,
  offer,
  readExport,
  useExport,
} from '../src';
import { Plus } from '../src/icons';

const SHAPES = ['Square', 'Circle', 'Star', 'Arrow', 'Cloud', 'Heart'];

/** For the tests: a menu with things to choose by their looks, and the card of an export. */
function Page() {
  const [ran, setRan] = useState('nothing');
  const [folded, setFolded] = useState(false);
  const [gone, setGone] = useState(false);
  const [details, setDetails] = useState(false);
  const { phase, start, close } = useExport();
  const named = location.search === '?named';
  const shapes = SHAPES.map((name) => ({
    ...offer(name, name, () => document.getElementById('content')!.focus(), {
      enabled: name !== 'Star',
      icon: (
        <svg width="20" height="20" aria-hidden="true">
          <rect x="3" y="3" width="14" height="14" fill="currentColor" />
        </svg>
      ),
    }),
    keys: name === 'Circle' ? 'Alt-C' : '',
  }));
  const wait = (stop: AbortSignal) =>
    new Promise<void>((done, fail) => {
      addEventListener('made', () => done(), { once: true });
      stop.addEventListener('abort', () => fail(new Error('Stopped')));
    });
  return (
    <TooltipProvider>
      <main style={{ padding: 40, minHeight: 500 }}>
        <h1>Insert and export</h1>
        <CommandDropdown
          label="Insert"
          align="start"
          trigger={<LabelButton label="Insert" icon={<Plus size={16} aria-hidden="true" />} />}
          before={(choose) => (
            <MenuPictures label="Shapes" commands={shapes} choose={choose} named={named} />
          )}
          groups={[
            [
              { ...offer('row', 'Row', () => setRan('row')), checked: true },
              offer('column', 'Column', () => setRan('column')),
            ],
          ]}
        />
        {!gone && (
          <Button
            onClick={() =>
              start('PDF', async (stop) => {
                await wait(stop);
                const answer = new Blob(['{"file":"build/plan.pdf"}\n', 'one\ntwo']);
                const [{ file }, content] = await readExport<{ file: string }>(answer);
                return {
                  file,
                  content,
                  looks: [
                    { words: 'The font `Plain` is not in the file.' },
                    {
                      words: 'A picture has no description.',
                      go: { label: 'Go to page 2', run: () => setRan('page 2') },
                    },
                  ],
                };
              })
            }
          >
            Export
          </Button>
        )}
        <Button
          onClick={() =>
            start('web page', async (stop) => {
              await wait(stop);
              throw new Error('The folder `build` cannot be written to.');
            })
          }
        >
          Export badly
        </Button>
        <Button onClick={() => setFolded(true)}>Fold</Button>
        <Button onClick={() => setGone(true)}>Take away</Button>
        <Button aria-controls="details" onClick={() => setDetails(!details)}>
          Details
        </Button>
        <input aria-label="Name" />
        <p id="content" tabIndex={-1}>
          Ran {ran}
        </p>
      </main>
      <SidePanel
        id="details"
        mode="panel"
        title="Details"
        open={details}
        onClose={() => setDetails(false)}
      >
        <p>Details</p>
      </SidePanel>
      <ExportCard
        phase={phase}
        onClose={close}
        onLost={() => document.getElementById('content')!.focus()}
        folded={folded}
        onUnfold={() => setFolded(false)}
      />
    </TooltipProvider>
  );
}

createRoot(document.getElementById('root')!).render(<Page />);
