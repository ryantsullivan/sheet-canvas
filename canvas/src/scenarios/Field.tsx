import { useLayoutEffect, useRef, useState, type InputHTMLAttributes } from 'react';

interface Props extends Omit<InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange'> {
  /** What it shows, and what it holds once it is being typed in. */
  shown: string;
  typed: string;
  /**
   * Takes what was typed. False when it was refused: then it stays, to be put right. `to` is
   * where the person goes from here: this field itself after Enter.
   */
  onCommit: (text: string, to: Element | null) => boolean;
  /** Enter was pressed, and what was typed is taken. */
  onEnter?: ((field: HTMLInputElement) => void) | undefined;
}

/** A value that is typed over in its place, as in a cell. */
export function Field({ shown, typed, onCommit, onEnter, ...rest }: Props) {
  // Null while nobody types.
  const [text, setText] = useState<string | null>(null);
  const [wrong, setWrong] = useState(false);
  const before = useRef('');
  const input = useRef<HTMLInputElement>(null);
  const typing = text !== null;
  // Before the next key, which would otherwise be added to what is there.
  useLayoutEffect(() => {
    if (typing) input.current?.select();
  }, [typing]);
  const stop = () => {
    setText(null);
    setWrong(false);
  };
  const commit = (to: Element | null): boolean => {
    if (text === null || text === before.current) {
      stop();
      return true;
    }
    if (!onCommit(text, to)) {
      setWrong(true);
      return false;
    }
    stop();
    return true;
  };
  return (
    <input
      type="text"
      size={8}
      autoComplete="off"
      spellCheck={false}
      {...rest}
      ref={input}
      value={text ?? shown}
      aria-invalid={wrong || undefined}
      onFocus={(e) => {
        if (rest.readOnly || text !== null) return;
        before.current = typed;
        setText(typed);
        const field = e.currentTarget;
        // A click puts the caret where it landed, after this.
        requestAnimationFrame(() => {
          if (document.activeElement === field && field.value === typed) field.select();
        });
      }}
      onChange={(e) => {
        setText(e.target.value);
        setWrong(false);
      }}
      onBlur={(e) => commit(e.relatedTarget)}
      onKeyDown={(e) => {
        if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
          e.preventDefault();
          if (!commit(e.currentTarget)) return;
          // Still in it, so what is typed next counts from here.
          before.current = text ?? typed;
          setText(before.current);
          onEnter?.(e.currentTarget);
        } else if (e.key === 'Escape' && text !== null && text !== before.current) {
          // Only what was typed goes, and not the panel.
          e.preventDefault();
          setText(before.current);
          setWrong(false);
        }
      }}
    />
  );
}
