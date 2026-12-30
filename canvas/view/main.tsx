// A workbook inside a conversation: `pnpm canvas` builds this into canvas/dist/conversation.html, and
// the engine gives it to the apps that show such pages (`crates/sheet-canvas/src/view.rs`).
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '@canvas/design/styles.css';
import '@sheet-canvas/grid/styles.css';
import '@sheet-canvas/dashboard/styles.css';
import './view.css';
import { TooltipProvider, THE_AI } from '@canvas/design';
import { Host } from '@canvas/design/view';
import { version } from '../package.json';
import { View } from './View';

const root = document.getElementById('root')!;

Host.connect('sheet-canvas', version).then(
  (host) =>
    createRoot(root).render(
      <StrictMode>
        <TooltipProvider>
          <View host={host} />
        </TooltipProvider>
      </StrictMode>,
    ),
  () => {
    root.firstElementChild!.textContent = `This page shows a workbook inside a conversation with ${THE_AI}, and it cannot find one here.`;
  },
);
