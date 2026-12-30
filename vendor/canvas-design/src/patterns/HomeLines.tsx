import { THE_AI } from '../ai';
import { useId, type MouseEvent, type ReactNode } from 'react';
import { Button } from '../components/Button';
import { ChevronRight } from '../icons';
import {
  capital,
  keyOf,
  waitingWords,
  type DeletedFile,
  type FileKind,
  type HomeFile,
} from './homeFiles';

/** The name of the line with the deleted files. */
export const DELETED = 'Deleted';

/** The name of the line with the files in which something waits for the person. */
export const WAITING = 'Waiting for you';

/** One line of the page: its name and how many files are behind it, or what else it says of them. */
export interface HomeLine {
  name: string;
  count: number;
  says?: string;
}

/** One quiet line for each group of files, which opens on a list of them. */
export function HomeLines({
  lines,
  open,
  onOpen,
  children,
}: {
  lines: HomeLine[];
  /** The line that is open. */
  open: string | null;
  onOpen: (line: string | null) => void;
  /** Its list. */
  children: ReactNode;
}) {
  const id = useId();
  if (lines.length === 0) return null;
  return (
    <div className="dc-home-lines">
      {lines.map(({ name, count, says }) => (
        <button
          key={name}
          type="button"
          data-waiting={name === WAITING || undefined}
          aria-expanded={name === open}
          aria-controls={name === open ? id : undefined}
          onClick={() => onOpen(name === open ? null : name)}
        >
          <ChevronRight size={14} aria-hidden="true" />
          {says ? `${name}: ${says}` : `${name} (${count.toLocaleString('en')})`}
        </button>
      ))}
      {open && (
        <ul id={id} aria-label={open}>
          {children}
        </ul>
      )}
    </div>
  );
}

/** A file in which something waits for the person. Its card has what else can be done with it. */
export function WaitingRow({
  file,
  kind,
  onFollow,
}: {
  file: HomeFile;
  kind: FileKind;
  /** A press on its link, before the browser follows it. */
  onFollow: (e: MouseEvent, file: HomeFile) => void;
}) {
  return (
    <li data-about={keyOf(file)}>
      <div className="dc-file-row">
        {kind.icon}
        <a className="dc-file-open" href={file.href} onClick={(e) => onFollow(e, file)}>
          <strong>{file.title}</strong>
          <span>
            {waitingWords(file.waiting!)} from {THE_AI}
          </span>
          <span className="dc-file-path">{file.path}</span>
        </a>
      </div>
    </li>
  );
}

/** A deleted file, with the way to put it back. */
export function DeletedRow({
  file,
  kind,
  kinds,
  onPutBack,
}: {
  file: DeletedFile;
  kind: FileKind;
  /** Whether to say what kind it is. */
  kinds: boolean;
  onPutBack: (file: DeletedFile) => void;
}) {
  return (
    <li>
      <div className="dc-file-row">
        {kind.icon}
        <span className="dc-file-words">
          <strong>{file.title}</strong>
          <span>
            {[kinds && capital(kind.one), `deleted ${file.when}`].filter(Boolean).join(', ')}
            {file.uncommitted && '. It was never committed, so only this computer has it.'}
          </span>
          <span className="dc-file-path">{file.path}</span>
        </span>
        <Button
          size="sm" // The second press of a double click would land on the file that moved up.
          onClick={(e) => e.detail < 2 && onPutBack(file)}
        >
          Put back<span className="dc-sr-only"> {file.title}</span>
        </Button>
      </div>
    </li>
  );
}
