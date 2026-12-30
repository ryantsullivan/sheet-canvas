import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '../src/styles/index.css';
import { Button, LiveBlock } from '../src';

/** For the tests, which answer for the engine: two blocks of other files in a doc. */
function Page() {
  const [view, setView] = useState('Costs!A1:B3');
  return (
    <main style={{ padding: 40, maxWidth: 640 }}>
      <h1>Blocks in a doc</h1>
      <LiveBlock
        block={{ kind: 'sheet', src: 'unit-costs.sheet', view }}
        height={200}
        what="workbook"
      />
      <LiveBlock block={{ kind: 'deck', src: 'gone.deck' }} height={200} what="deck" />
      <Button onClick={() => setView('Costs!A1:B9')}>Show more rows</Button>
    </main>
  );
}

createRoot(document.getElementById('root')!).render(<Page />);
