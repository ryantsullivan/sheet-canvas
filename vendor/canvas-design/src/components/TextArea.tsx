import {
  useCallback,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentPropsWithRef,
} from 'react';

/** Where a place in the words `was` is in the words `now`. */
export function placeAfter(was: string, now: string, at: number): number {
  const most = Math.min(was.length, now.length);
  let start = 0;
  while (start < most && was[start] === now[start]) start++;
  let end = 0;
  while (end < most - start && was.at(-1 - end) === now.at(-1 - end)) end++;
  if (at <= start) return at;
  return at >= was.length - end ? at + now.length - was.length : now.length - end;
}

type Props = Omit<ComponentPropsWithRef<'textarea'>, 'value' | 'defaultValue' | 'children'> & {
  value: string;
};

/**
 * A field for more than one line, used like `<textarea value onChange>`, with two differences. Undo takes
 * back a run of typing, where React's own leaves one letter for each press in Chrome. And when something
 * else changes the words, such as Claude or another tab, the caret stays where it was among them.
 */
export function TextArea({ value, ref, ...props }: Props) {
  const field = useRef<HTMLTextAreaElement>(null);
  const [first] = useState(value);
  useImperativeHandle(ref, () => field.current!, []);
  const hold = useCallback((el: HTMLTextAreaElement | null) => {
    field.current = el;
    // React sets what a field began with after each letter. That writes in the field, so the browser ends
    // the run that undo takes back. Nothing here goes back to those first words.
    if (el)
      Object.defineProperty(el, 'defaultValue', {
        configurable: true,
        get: () => el.value,
        set: () => {},
      });
  }, []);
  useLayoutEffect(() => {
    const el = field.current!;
    const { value: was, selectionStart, selectionEnd, selectionDirection } = el;
    if (was === value) return;
    el.value = value;
    // The caret of a field without the focus is nobody's, and setting it can take the focus in Safari.
    if (document.activeElement === el)
      el.setSelectionRange(
        placeAfter(was, value, selectionStart),
        placeAfter(was, value, selectionEnd),
        selectionDirection,
      );
  });
  return <textarea {...props} ref={hold} defaultValue={first} />;
}
