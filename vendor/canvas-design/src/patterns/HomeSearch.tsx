import { useId, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react';
import type { FileKind, HomeFile } from './homeFiles';
import { keyOf } from './homeFiles';

/** The field that finds files. While it has the keys and is empty, the files opened last are under it. */
export function HomeSearch({
  label,
  value,
  onChange,
  recent,
  kinds,
  onFollow,
  onEnter,
  onDown,
  onLeave,
}: {
  label: string;
  value: string;
  onChange: (text: string) => void;
  /** The files opened last. */
  recent: HomeFile[];
  kinds: FileKind[];
  /** A press on one of them, before the browser follows it. */
  onFollow: (e: MouseEvent, file: HomeFile) => void;
  /** Opens the first of what was found. */
  onEnter: () => void;
  /** The keys go to the first of what was found. */
  onDown: () => void;
  /** The keys went somewhere else. */
  onLeave: () => void;
}) {
  const id = useId();
  const box = useRef<HTMLDivElement>(null);
  const [within, setWithin] = useState(false);
  const [closed, setClosed] = useState(false);
  const open = within && !closed && !value && recent.length > 0;
  const field = () => box.current?.querySelector('input');
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === 'Escape') {
      if (open) {
        field()?.focus();
        setClosed(true);
      } else onChange('');
      return;
    }
    const modified = e.ctrlKey || e.metaKey || e.altKey || e.shiftKey;
    if (value && !modified && (e.key === 'Enter' || e.key === 'ArrowDown')) {
      e.preventDefault();
      return e.key === 'Enter' ? onEnter() : onDown();
    }
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (!step || modified || value) return;
    if (!open) {
      if (step > 0 && recent.length > 0) {
        e.preventDefault();
        setClosed(false);
      }
      return;
    }
    e.preventDefault();
    const all = [field(), ...(box.current?.querySelectorAll('a') ?? [])];
    const at = all.findIndex((one) => one === document.activeElement);
    all[Math.min(Math.max(at + step, 0), all.length - 1)]?.focus();
  };
  return (
    <div
      ref={box}
      className="dc-home-search"
      onFocus={() => setWithin(true)}
      onBlur={(e) => {
        if (e.currentTarget.contains(e.relatedTarget)) return;
        setWithin(false);
        onLeave();
        setClosed(false);
      }}
      onKeyDown={onKeyDown}
    >
      <input
        type="search"
        className="dc-field"
        aria-label={label}
        aria-describedby={open ? id : undefined}
        placeholder={label}
        value={value}
        onClick={() => setClosed(false)}
        onChange={(e) => onChange(e.target.value)}
      />
      {open && (
        // A press keeps the keys in the field, as the list would go before the press is over.
        <div className="dc-home-recent" onMouseDown={(e) => e.preventDefault()}>
          <h2 id={id}>Opened last</h2>
          <ul aria-labelledby={id}>
            {recent.map((file) => (
              <li key={keyOf(file)}>
                <a href={file.href} onClick={(e) => onFollow(e, file)}>
                  {kinds.find((k) => k.id === file.kind)?.icon}
                  <span>{file.title || file.path}</span>
                  <span className="dc-file-path">{file.path}</span>
                </a>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
