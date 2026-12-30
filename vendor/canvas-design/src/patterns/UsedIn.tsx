import { useRef, type MouseEvent, type ReactNode, type RefObject } from 'react';
import { Dialog } from 'radix-ui';
import { Button, IconButton } from '../components/Button';
import { cameFromBeforePress, giveBack, leaveGoneOn } from '../components/focus';
import { X } from '../icons';
import { called, keyOf, type FileKind, type HomeFile } from './homeFiles';
import { saysLoss, saysUnknown, saysUnread, saysUse, type Usage } from './links';

/** More than these are not told one by one. */
const MOST = 200;

type KindOf = (id?: string) => FileKind;

/** Something that is asked or told about a file over the page. The keys go back to where they were. */
export function FileDialog({
  title,
  className = '',
  first,
  onClose,
  children,
}: {
  title: string;
  className?: string;
  /** What has the keys as it opens. Left out, it is the dialog itself. */
  first?: RefObject<HTMLElement | null>;
  onClose: () => void;
  children: ReactNode;
}) {
  const from = useRef<ReturnType<typeof cameFromBeforePress>>(undefined);
  if (from.current === undefined) from.current = cameFromBeforePress();
  const content = useRef<HTMLDivElement>(null);
  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="dc-dialog-overlay" />
        <Dialog.Content
          ref={content}
          className={`dc-dialog dc-file-dialog ${className}`}
          aria-describedby={undefined}
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            (first?.current ?? content.current)?.focus();
          }}
          onCloseAutoFocus={(e) => {
            if (leaveGoneOn(e)) return;
            e.preventDefault();
            giveBack(from.current ?? null);
          }}
        >
          <header className="dc-dialog-header">
            <Dialog.Title className="dc-dialog-title">{title}</Dialog.Title>
            <Dialog.Close asChild>
              <IconButton label="Close" size="sm">
                <X size={16} aria-hidden="true" />
              </IconButton>
            </Dialog.Close>
          </header>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** Every place that uses a file, each a way there where `onFollow` is given. */
function Places({
  usage,
  kindOf,
  onFollow,
}: {
  usage: Usage;
  kindOf: KindOf;
  onFollow?: (e: MouseEvent, href: string) => void;
}) {
  const all = usage.used.flatMap((file) => file.places.map((place) => ({ file, place })));
  return (
    <ul className="dc-used">
      {all.slice(0, MOST).map(({ file, place }, i) => {
        const { one, icon } = kindOf(file.kind);
        const words = (
          <>
            {icon}
            <span>
              <strong>{file.title}</strong>
              {/* The heading that a place is under can be the title. */}
              <span>
                {saysUse(one, place.where === file.title ? { ...place, where: '' } : place)}
              </span>
              <span className="dc-file-path">{file.path}</span>
            </span>
          </>
        );
        return (
          <li key={`${keyOf(file)} ${i}`}>
            {onFollow && place.href ? (
              <a href={place.href} onClick={(e) => onFollow(e, place.href!)}>
                {words}
              </a>
            ) : (
              <div>{words}</div>
            )}
          </li>
        );
      })}
      {all.length > MOST && <li>And {(all.length - MOST).toLocaleString('en')} more places.</li>}
    </ul>
  );
}

/** Where a file is used. `usage` is null while that is being read. */
export function UsedInDialog({
  file,
  usage,
  problem,
  kindOf,
  onFollow,
  onClose,
}: {
  file: HomeFile;
  usage: Usage | null;
  problem: string | null;
  kindOf: KindOf;
  onFollow: (e: MouseEvent, href: string) => void;
  onClose: () => void;
}) {
  const unread = usage && saysUnread(usage, kindOf);
  return (
    <FileDialog title={`Where ${called(file)} is used`} onClose={onClose}>
      <div className="dc-dialog-body">
        <div role="status">
          {!usage && !problem && <p>Looking through the files…</p>}
          {usage?.used.length === 0 && (
            <p>
              {unread
                ? 'None of the files that could be read shows it or links to it.'
                : 'No other file in this project shows it or links to it.'}
            </p>
          )}
        </div>
        {problem && <p role="alert">{problem}</p>}
        {usage && usage.used.length > 0 && (
          <Places usage={usage} kindOf={kindOf} onFollow={onFollow} />
        )}
        {unread && (
          <p className="dc-file-note">
            {unread}, {saysUnknown(usage)}.
          </p>
        )}
      </div>
    </FileDialog>
  );
}

/** Asks before a file goes that others use. */
export function DeleteUsedDialog({
  file,
  usage,
  kindOf,
  onAnswer,
}: {
  file: HomeFile;
  usage: Usage;
  kindOf: KindOf;
  onAnswer: (deletes: boolean) => void;
}) {
  const cancel = useRef<HTMLButtonElement>(null);
  const unread = saysUnread(usage, kindOf);
  return (
    <FileDialog title={`Delete ${called(file)}?`} first={cancel} onClose={() => onAnswer(false)}>
      <div className="dc-dialog-body">
        <p>{saysLoss(usage, file)}</p>
        <Places usage={usage} kindOf={kindOf} />
        {unread && (
          <p className="dc-file-note">
            {unread}, {saysUnknown(usage)}.
          </p>
        )}
      </div>
      <footer className="dc-dialog-footer">
        <Button ref={cancel} onClick={() => onAnswer(false)}>
          Keep it
        </Button>
        <Button variant="danger" onClick={() => onAnswer(true)}>
          Delete it
        </Button>
      </footer>
    </FileDialog>
  );
}
