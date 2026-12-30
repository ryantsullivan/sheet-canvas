import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { keepTheme, THE_AI } from '@canvas/design';
import '@canvas/design/styles.css';
import '@sheet-canvas/grid/styles.css';
import '@sheet-canvas/dashboard/styles.css';
import './canvas.css';
import wasm from './generated/sheet.wasm?url';
import { describe, person } from './live/books';
import { LiveWorkbook } from './live/LiveWorkbook';
import { Spares } from './live/module';
import { Page } from './Page';
import { NotHere } from './Unopened';
import { Workbooks } from './Workbooks';

keepTheme();
const root = createRoot(document.getElementById('root')!);

const say = (words: string) =>
  root.render(
    <p className="sc-empty" role="status">
      {words}
    </p>,
  );

async function open(path: string | null) {
  // The module compiles while the engine looks.
  const spares = WebAssembly.compileStreaming(fetch(wasm)).then((module) => Spares.of(module));
  spares.catch(() => {});
  const name = person().catch(() => undefined);
  // A path that cannot be one of a workbook is one that is not there.
  const book = path ? await describe(path).catch(() => null) : null;
  if (!book) {
    if (!path) document.title = 'Workbooks';
    root.render(<StrictMode>{path ? <NotHere path={path} /> : <Workbooks />}</StrictMode>);
    return;
  }
  const workbook = new LiveWorkbook(book.path, await spares, await name, book.project);
  const title = () => {
    const { name } = workbook.getState();
    if (name && document.title !== name) document.title = name;
  };
  workbook.subscribe(title);
  root.render(
    <StrictMode>
      <Page workbook={workbook} />
    </StrictMode>,
  );
}

say('Opening the workbook');
open(new URLSearchParams(location.search).get('sheet')).catch(() =>
  say(
    `The engine is not answering. Ask ${THE_AI} to open the workbook again, and use the new link.`,
  ),
);
