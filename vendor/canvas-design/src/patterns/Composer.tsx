import { THE_AI_FIRST } from '../ai';
import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { sendsWords } from '../commands';
import { Button, Kbd } from '../components/Button';
import { wayBack } from '../components/focus';
import { afterPress } from '../components/press';
import { TextArea } from '../components/TextArea';

export interface ComposerProps {
  /** The accessible name of the text field. */
  label: string;
  placeholder: string;
  submitLabel: string;
  initial?: string;
  /** Words typed here before the composer went away, from `onWords`: they are not sent yet. */
  kept?: string;
  /**
   * The words as they are typed, and none once they were sent or thrown away. A place that takes the
   * composer off the page while words wait in it keeps them, and gives them back as `kept`.
   */
  onWords?: (words: string) => void;
  /** What takes the words keeps them through a reload too, so the browser does not ask before the page closes. */
  stored?: boolean;
  autoFocus?: boolean;
  /** Something to choose for the comment, before the buttons: a tick that sends it to Claude, say. */
  choice?: ReactNode;
  /** Buttons only show once the keys are in it or it has text. */
  compact?: boolean;
  /** The comment goes to Claude whatever it says. */
  toClaude?: boolean;
  /**
   * True when the text asks Claude (`asksAi`, say). The composer then says, quietly, that
   * Claude will be asked to answer.
   */
  mentionsClaude?: (text: string) => boolean;
  onSubmit: (body: string) => void;
  /** The words are thrown away: by Cancel, or by Escape where there are none. */
  onCancel: () => void;
  /**
   * Escape left the words waiting. It puts the keys where the person goes on, where that is not what had
   * them before.
   */
  onLeave?: () => void;
}

/**
 * A text field for a comment: Mod-Enter posts, Cancel throws the words away, and Escape leaves it. Words
 * that were typed wait there then, and without any it cancels. A composer that stays gives the keys back
 * to what had them, or to the content.
 */
export function Composer({
  label,
  placeholder,
  submitLabel,
  initial = '',
  kept,
  onWords,
  stored,
  autoFocus,
  choice,
  compact,
  toClaude,
  mentionsClaude,
  onSubmit,
  onCancel,
  onLeave,
}: ComposerProps) {
  const [value, setValue] = useState(kept || initial);
  const [focused, setFocused] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const ref = useRef<HTMLTextAreaElement>(null);
  const hintId = useId();
  const [way] = useState(wayBack);
  const callOff = useRef<() => void>(undefined);

  useEffect(() => {
    if (!autoFocus) return;
    const el = ref.current;
    if (!el) return;
    el.focus({ preventScroll: true });
    el.setSelectionRange(el.value.length, el.value.length);
  }, [autoFocus]);

  const empty = !value.trim();
  // Unless they are stored, words that were not sent are nowhere else, so the browser asks before the page closes on them.
  const unsent = !empty && value.trim() !== initial.trim();
  useEffect(() => {
    if (!unsent || stored) return;
    const ask = (e: BeforeUnloadEvent) => e.preventDefault();
    addEventListener('beforeunload', ask);
    return () => removeEventListener('beforeunload', ask);
  }, [unsent, stored]);
  const submit = () => {
    if (empty) return;
    onWords?.('');
    onSubmit(value.trim());
    setValue('');
  };
  const leave = () => {
    setFocused(false);
    if (!box.current?.contains(document.activeElement)) return;
    (document.activeElement as HTMLElement).blur();
    way.back();
  };
  const cancel = () => {
    setValue(initial);
    onWords?.('');
    onCancel();
    leave();
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      if (!unsent) return cancel();
      onLeave?.();
      leave();
    }
  };
  const open = !compact || focused || !empty;
  const asksClaude = !toClaude && !!mentionsClaude?.(value);

  return (
    <div
      ref={box}
      className="dc-composer"
      data-open={open || undefined}
      onKeyDown={(e) => {
        // From anywhere in it, a choice and the buttons too.
        if (!sendsWords(e.nativeEvent)) return;
        e.preventDefault();
        submit();
      }}
      onFocus={() => {
        callOff.current?.();
        setFocused(true);
      }}
      onBlur={(e) => {
        // The buttons stay while the keys go to them, and what is pressed stays under the pointer.
        if (!e.currentTarget.contains(e.relatedTarget))
          callOff.current = afterPress(() => setFocused(false));
      }}
    >
      <TextArea
        ref={ref}
        className="dc-composer-field"
        aria-label={label}
        aria-describedby={hintId}
        placeholder={placeholder}
        value={value}
        rows={compact && !open ? 1 : 2}
        onChange={(e) => {
          setValue(e.target.value);
          onWords?.(e.target.value);
        }}
        onKeyDown={onKeyDown}
        onFocus={(e) => way.came(e.currentTarget, e.relatedTarget)}
        onBlur={(e) => way.left(e.currentTarget)}
      />
      <p id={hintId} className="dc-composer-hint" hidden={!open}>
        {asksClaude ? `${THE_AI_FIRST} will be asked to answer this.` : null}
      </p>
      {open && (
        <div className="dc-composer-actions">
          {choice ? (
            <span className="dc-composer-choice">{choice}</span>
          ) : (
            <span className="dc-composer-keys" aria-hidden="true">
              <Kbd keys="Mod-Enter" />
            </span>
          )}
          <span className="dc-composer-buttons">
            <Button size="sm" variant="ghost" onClick={cancel}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={empty}
              onClick={() => {
                submit();
                setFocused(false);
              }}
            >
              {submitLabel}
            </Button>
          </span>
        </div>
      )}
    </div>
  );
}
