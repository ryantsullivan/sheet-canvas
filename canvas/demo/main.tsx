import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '@canvas/design/styles.css';
import '@sheet-canvas/grid/styles.css';
import '@sheet-canvas/dashboard/styles.css';
import '../src/canvas.css';
import { Page } from '../src/Page';
import { MockWorkbook } from '../mock/MockWorkbook';

// &theme=light|dark, &claude=1 shows Claude at work, &rows=100000
const query = new URLSearchParams(location.search);
const theme = query.get('theme');
if (theme) document.documentElement.dataset.theme = theme;

const workbook = new MockWorkbook(Number(query.get('rows') ?? 5000));
Object.assign(window, { workbook });
if (query.has('claude'))
  workbook.set({
    claude: {
      status: 'Filling the forecast',
      sheet: 'plan',
      range: { top: 11, left: 3, bottom: 14, right: 6 },
    },
  });

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <Page workbook={workbook} />
  </StrictMode>,
);
