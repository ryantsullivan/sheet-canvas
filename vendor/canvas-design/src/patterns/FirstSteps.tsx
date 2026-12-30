import type { ReactNode } from 'react';
import type { Command } from '../commands';
import { Button, IconButton } from '../components/Button';
import { X } from '../icons';

/**
 * The ways to go on where there is nothing yet, as buttons that do the thing. `under` the content of a new
 * file it is a bar that can be closed. `instead` of content it stands in the middle, with a heading.
 */
export function FirstSteps({
  where = 'under',
  title,
  children,
  commands,
  onClose,
}: {
  where?: 'under' | 'instead';
  /** "What comes next?", or what is empty: "This deck has no slides". */
  title: string;
  /** A sentence more, such as how to ask Claude in the chat. */
  children?: ReactNode;
  /** Two to four, one of which asks Claude. */
  commands: Command[];
  /** Closes it for good, for this file. Once the person has started, leave it out by yourself. */
  onClose?: () => void;
}) {
  return (
    <section className="dc-first-steps" data-where={where} aria-label="Where to begin">
      {where === 'instead' ? <h2>{title}</h2> : <p>{title}</p>}
      {children && <p>{children}</p>}
      <div>
        {commands.map((c) => (
          <Button key={c.id} size="sm" disabled={!c.enabled} onClick={c.run}>
            {c.icon}
            {c.title}
          </Button>
        ))}
      </div>
      {onClose && (
        <IconButton label="Close" size="sm" onClick={onClose}>
          <X size={16} aria-hidden="true" />
        </IconButton>
      )}
    </section>
  );
}
