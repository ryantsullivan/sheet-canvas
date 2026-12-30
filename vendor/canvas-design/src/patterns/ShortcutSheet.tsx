import { useLayoutEffect, useRef, type ReactNode } from 'react';
import { Dialog } from 'radix-ui';
import type { Command } from '../commands';
import { IconButton, Kbd } from '../components/Button';
import { cameFromBeforePress, giveBack, leaveGoneOn } from '../components/focus';
import { X } from '../icons';

/** Every key of the page on one sheet, from the same list that runs them. */
export function ShortcutSheet({
  commands,
  more = [],
  typed = [],
  open,
  onOpenChange,
}: {
  commands: Command[];
  /** Keys that work on the content itself and are no commands: a heading, then names and keys. */
  more?: [heading: string, keys: [title: string, keys: string][]][];
  /** What turns into something as it is typed, such as "# " into a heading. It comes last. */
  typed?: [heading: string, signs: [title: string, text: string][]][];
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  // The sheet opens by a key too, so it is told where focus goes back to.
  const sheet = useRef<HTMLDivElement>(null);
  const from = useRef<ReturnType<typeof cameFromBeforePress>>(null);
  useLayoutEffect(() => {
    if (open) from.current = cameFromBeforePress();
  }, [open]);
  const row = ([title]: [string, string], shown: ReactNode) => (
    <div key={title}>
      <dt>{title}</dt>
      <dd>{shown}</dd>
    </div>
  );
  const groups: [string, [string, string][]][] = [
    ...more,
    ...[...new Set(commands.map((c) => c.group))].map((group): [string, [string, string][]] => [
      group,
      commands.filter((c) => c.group === group && c.keys).map((c) => [c.title, c.keys]),
    ]),
  ];
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dc-dialog-overlay" />
        <Dialog.Content
          ref={sheet}
          className="dc-dialog dc-keys"
          aria-describedby={undefined}
          onOpenAutoFocus={(e) => {
            // Not on Close: the arrow keys scroll the sheet, and no tooltip takes the first Escape.
            e.preventDefault();
            sheet.current?.focus();
          }}
          onCloseAutoFocus={(e) => {
            if (leaveGoneOn(e)) return;
            e.preventDefault();
            giveBack(from.current);
          }}
        >
          <header className="dc-dialog-header">
            <Dialog.Title className="dc-dialog-title">Keyboard shortcuts</Dialog.Title>
            <Dialog.Close asChild>
              <IconButton label="Close" size="sm">
                <X size={16} aria-hidden="true" />
              </IconButton>
            </Dialog.Close>
          </header>
          <div className="dc-keys-list">
            {groups
              .filter(([, keys]) => keys.length > 0)
              .map(([group, keys]) => (
                <section key={group}>
                  <h3>{group}</h3>
                  <dl>{keys.map((k) => row(k, <Kbd keys={k[1]} />))}</dl>
                </section>
              ))}
            {typed.map(([heading, signs]) => (
              <section key={heading}>
                <h3>{heading}</h3>
                <dl>{signs.map((s) => row(s, <code>{s[1]}</code>))}</dl>
              </section>
            ))}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
