import { StrictMode, useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import '@canvas/design/styles.css';
import '../src/dashboard.css';
import { TooltipProvider } from '@canvas/design';
import { Dashboard } from '../src';
import { DemoWorkbook } from './workbook';

declare global {
  interface Window {
    workbook: DemoWorkbook;
    asked: string[];
  }
}

// ?theme=light|dark, &readonly=1, &controls=1 for the example that has some, #tile=<id>
const query = new URLSearchParams(location.search);
const theme = query.get('theme');
if (theme) document.documentElement.dataset.theme = theme;
window.asked = [];

const tileIn = () => new URLSearchParams(location.hash.slice(1)).get('tile');

function Demo({ workbook }: { workbook: DemoWorkbook }) {
  const [tile, setTile] = useState(tileIn);
  useEffect(() => {
    const follow = () => setTile(tileIn());
    addEventListener('hashchange', follow);
    return () => removeEventListener('hashchange', follow);
  }, []);
  return (
    <TooltipProvider>
      <main>
        <Dashboard
          source={workbook}
          readOnly={query.has('readonly')}
          goTo={tile}
          linkTo={(tile) => `${location.origin}${location.pathname}#tile=${tile}`}
          onShowCells={(range) => window.asked.push(`cells ${range}`)}
          onExplain={(what) => window.asked.push(`explain ${JSON.stringify(what)}`)}
        />
      </main>
    </TooltipProvider>
  );
}

window.workbook = await (query.has('controls')
  ? DemoWorkbook.open('plan', 'lake')
  : DemoWorkbook.open('dashboard'));
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Demo workbook={window.workbook} />
  </StrictMode>,
);
