import { Fragment, useState } from 'react';
import type { ReactNode } from 'react';
import { Badge, Button, Card, Stack, type ButtonProps } from '@kit';

import { requests } from './data/requests';

interface RowProps {
  title: string;
  children?: ReactNode;
}

export const tweaks = {
  gap: { type: 'slider', label: 'Gap', min: 0, max: 32, value: 12 },
  accent: { type: 'color', label: 'Accent', value: 'var(--color-accent)' },
  dense: { type: 'toggle', label: 'Dense rows', value: false },
} as const;

/** One request in the list. */
function Row({ title, children, ...rest }: RowProps) {
  return (
    <Card padding="md" {...rest}>
      <h3 className="row-title">{title}</h3>
      {children}
    </Card>
  );
}

export default function Inbox() {
  const [open, setOpen] = useState<string | null>(null);
  const size: ButtonProps['size'] = 'sm';

  return (
    <main style={{ padding: 24, display: 'grid', gap: 'var(--space-4)' }}>
      {/* The title and its actions */}
      <header className="top">
        <h1>Approvals</h1>
        <p>
          Everything waiting for <b>you</b>, newest first.
        </p>
        <Stack direction="row" gap={2}>
          <Button size={size} variant="primary" onClick={() => setOpen('new')}>
            Approve all
          </Button>
          <Button variant="quiet" disabled>Later</Button>
          <Badge tone="info" count={3} />
        </Stack>
      </header>

      <section aria-label="Requests">
        {requests.length === 0 && <p className="empty">Nothing is waiting.</p>}
        {requests.map((request) => (
          <Row key={request.id} title={request.title}>
            <span>From {request.from}</span>
            <Button variant="quiet">Open</Button>
          </Row>
        ))}
      </section>

      {open ? (
        <>
          <aside>
            <h2>Details</h2>
          </aside>
          <Fragment key="foot">
            <footer>{`Opened ${open}`}</footer>
          </Fragment>
        </>
      ) : null}
    </main>
  );
}
