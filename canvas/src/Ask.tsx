import { useId, useState, type ReactNode } from 'react';
import { Dialog } from 'radix-ui';
import { Button, IconButton } from '@canvas/design';
import { ICON_SIZE, X } from '@canvas/design/icons';

export interface AskProps {
  title: string;
  label: string;
  hint: string;
  /** What stands in the field at first. */
  value: string;
  /** What the text comes to, or null when it is nothing that can be used. */
  shows: (text: string) => ReactNode | null;
  /** What is said when it is nothing that can be used. */
  problem: string;
  /** Another way to choose than typing, over the field. It gives what the field then says. */
  choose?: (text: string, onChange: (text: string) => void) => ReactNode;
  /** Takes away what there is, when that can be done here. */
  remove?: (() => void) | undefined;
  onTake: (text: string) => void;
  onClose: () => void;
  /** Puts the keyboard where it belongs, once this no longer holds it. */
  onClosed: () => void;
}

/** Asks for one thing in words, and shows what it comes to while it is typed. */
export function Ask(props: AskProps) {
  const { title, label, hint, value, shows, problem, choose, remove, onTake, onClose, onClosed } =
    props;
  const id = useId();
  const [text, setText] = useState(value);
  const typed = text.trim();
  const result = typed ? shows(typed) : null;
  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="dc-dialog-overlay" />
        <Dialog.Content
          className="dc-dialog sc-ask"
          aria-describedby={`${id}-hint`}
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            document.querySelector<HTMLInputElement>(`#${CSS.escape(id)}`)?.select();
          }}
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            // This comes a moment after the dialog went, and the person can be somewhere else by then.
            if (document.activeElement === document.body) onClosed();
          }}
        >
          <div className="dc-dialog-header">
            <Dialog.Title className="dc-dialog-title">{title}</Dialog.Title>
            <Dialog.Close asChild>
              <IconButton label="Close">
                <X size={ICON_SIZE.lg} aria-hidden="true" />
              </IconButton>
            </Dialog.Close>
          </div>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              if (result === null) return;
              onTake(typed);
              onClose();
            }}
          >
            {choose?.(typed, setText)}
            <label htmlFor={id}>{label}</label>
            <input
              id={id}
              className="dc-field"
              value={text}
              spellCheck={false}
              autoComplete="off"
              aria-invalid={typed !== '' && result === null}
              aria-describedby={`${id}-hint ${id}-shows`}
              onChange={(e) => setText(e.currentTarget.value)}
            />
            <p id={`${id}-hint`}>{hint}</p>
            <div className="sc-ask-end">
              <span id={`${id}-shows`} role="status">
                {typed && (result ?? problem)}
              </span>
              {remove && (
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    remove();
                    onClose();
                  }}
                >
                  Remove it
                </Button>
              )}
              <Button type="submit" size="sm" variant="primary" disabled={result === null}>
                Use it
              </Button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
