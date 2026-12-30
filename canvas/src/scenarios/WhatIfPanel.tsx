import { useEffect, useRef, useState } from 'react';
import { IconButton } from '@canvas/design';
import { ICON_SIZE, X } from '@canvas/design/icons';
import type { GridController } from '@sheet-canvas/grid';
import { Tabs } from 'radix-ui';
import { GoalsView } from './GoalsView';
import { ScenariosView } from './ScenariosView';
import type { ScenarioSource } from './source';

export interface WhatIfProps {
  source: ScenarioSource;
  grid: GridController;
  /** The open sheet. */
  sheet: string;
  readOnly: boolean;
  /** False while the other view is in front. */
  showing: boolean;
  /** On a dashboard no cells are in sight to be picked. */
  picking: boolean;
  onShowCells: (address: string) => void;
  /** Tells why something was not done. */
  onRefused: (why: string) => void;
  say: (words: string) => void;
}

/** What would happen if: scenarios side by side, and what moves a result or brings it to a goal. */
export function WhatIfPanel({
  id,
  hidden,
  onClose,
  ...props
}: Omit<WhatIfProps, 'showing'> & { id: string; hidden: boolean; onClose: () => void }) {
  const [wide, setWide] = useState(false);
  const [view, setView] = useState('scenarios');
  const panel = useRef<HTMLElement>(null);
  const focusPanel = () => panel.current?.focus({ preventScroll: true });
  useEffect(focusPanel, []);
  return (
    <aside
      id={id}
      hidden={hidden}
      ref={panel}
      tabIndex={-1}
      className="sc-scenarios"
      data-wide={(wide && view === 'scenarios') || undefined}
      aria-label="What if"
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || e.defaultPrevented) return;
        e.stopPropagation();
        onClose();
      }}
    >
      <Tabs.Root value={view} onValueChange={setView} className="sc-what-if">
        <header className="sc-scenarios-head">
          <h2>What if</h2>
          <IconButton size="sm" label="Close what if" onClick={onClose}>
            <X size={ICON_SIZE.lg} aria-hidden="true" />
          </IconButton>
        </header>
        <Tabs.List className="sc-what-if-views" aria-label="What if">
          <Tabs.Trigger value="scenarios">Scenarios</Tabs.Trigger>
          <Tabs.Trigger value="goals">Goals and drivers</Tabs.Trigger>
        </Tabs.List>
        {/* Both stay, with what was typed in them. Only the one that shows calculates. */}
        <Tabs.Content
          value="scenarios"
          className="sc-what-if-view"
          tabIndex={-1}
          forceMount
          hidden={view !== 'scenarios'}
        >
          <ScenariosView
            {...props}
            id={id}
            showing={!hidden && view === 'scenarios'}
            focusPanel={focusPanel}
            wide={wide}
            onWide={setWide}
          />
        </Tabs.Content>
        <Tabs.Content
          value="goals"
          className="sc-what-if-view"
          tabIndex={-1}
          forceMount
          hidden={view !== 'goals'}
        >
          <GoalsView
            {...props}
            showing={!hidden && view === 'goals'}
            onKept={() => {
              setView('scenarios');
              focusPanel();
            }}
          />
        </Tabs.Content>
      </Tabs.Root>
    </aside>
  );
}
