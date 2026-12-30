import { useState, type ComponentProps } from 'react';
import { Composer } from '@canvas/design';
import { useKeeper } from '../words';

type Props = Omit<ComponentProps<typeof Composer>, 'onSubmit' | 'initial' | 'onCancel'> & {
  /** Nothing can be sent now, for one because the connection is gone. The words stay. */
  readOnly: boolean;
  /** False when it was not done. */
  onSay: (text: string) => boolean;
  onCancel?: () => void;
  /** What it is about. What was typed for that before the page closed is there again. */
  about: string;
};

/** A field for a comment. What was not sent stays in it, so that nobody has to write it again. */
export function Write({ readOnly, onSay, onCancel, autoFocus, about, ...props }: Props) {
  const keeper = useKeeper();
  const [kept, setKept] = useState(() => ({ text: keeper?.written(about) ?? '', times: 0 }));
  const [held, setHeld] = useState(false);
  const keep = (text: string) => setKept((was) => ({ text, times: was.times + 1 }));
  return (
    <div
      onInput={(e) => {
        if (e.target instanceof HTMLTextAreaElement) keeper?.write(about, e.target.value);
      }}
    >
      <Composer
        key={kept.times}
        {...props}
        initial={kept.text}
        autoFocus={autoFocus || (kept.times > 0 && !!kept.text)}
        onSubmit={(text) => {
          const done = !readOnly && onSay(text);
          setHeld(readOnly);
          if (done) keeper?.write(about, '');
          if (!done || kept.text) keep(done ? '' : text);
        }}
        onCancel={() => {
          setHeld(false);
          keeper?.write(about, '');
          if (kept.text) keep('');
          onCancel?.();
        }}
      />
      {held && (
        <p role="status" className="sc-review-empty">
          {readOnly
            ? 'Not sent, because the workbook cannot be changed right now. Your words stay here.'
            : 'You can send this now.'}
        </p>
      )}
    </div>
  );
}
