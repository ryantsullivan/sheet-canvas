// A dashboard as one file: `pnpm canvas` builds it into canvas/dist/offline.html, and the export tool
// puts a workbook's cells in. It opens from a disk, without a server or a network.
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '@canvas/design/styles.css';
import '@sheet-canvas/dashboard/styles.css';
import './offline.css';
import { TooltipProvider } from '@canvas/design';
import { Dashboard } from '@sheet-canvas/dashboard';
import { OfflineBook, unpacked, type Saved } from './OfflineBook';

const root = document.getElementById('root')!;

async function open() {
  const [module, saved] = await Promise.all([
    unpacked('module').arrayBuffer().then(WebAssembly.compile),
    unpacked('saved').json() as Promise<Saved>,
  ]);
  const { dashboard } = await OfflineBook.open(module, saved, (why) => {
    view.unmount();
    picture(why);
  });
  const view = createRoot(root);
  const at = new Date(saved.at);
  const day = at.toLocaleString(undefined, { dateStyle: 'long', timeStyle: 'short' });
  view.render(
    <StrictMode>
      <TooltipProvider>
        <main>
          <Dashboard source={dashboard} />
        </main>
        <footer className="so-foot">
          This is {saved.book} as it was on <time dateTime={at.toISOString()}>{day}</time>. The
          filters and controls work here, and the numbers do not follow the workbook.
        </footer>
      </TooltipProvider>
    </StrictMode>,
  );
}

/** The dashboard as it was saved, where the browser cannot calculate. */
function picture(why: unknown) {
  console.error(why);
  const kept = document.querySelector('noscript')!.textContent;
  const said = document.createElement('p');
  said.className = 'so-said';
  said.setAttribute('role', 'status');
  said.textContent =
    'This browser cannot run the dashboard, so this is a picture of it as it was saved. Try another or a newer browser to use it.';
  const figure = document.createElement('div');
  figure.innerHTML = kept.slice(kept.indexOf('<figure'));
  root.replaceChildren(said, figure);
}

open().catch(picture);
