import { THE_AI } from '../ai';
import { useRef, type FocusEvent, type FormEvent, type RefObject } from 'react';
import { Popover } from 'radix-ui';
import { Button } from '../components/Button';
import { leaveToDialog } from '../components/focus';
import { notOutside, useOutsideOnlyCloses } from '../components/press';
import { FileInput, Plus } from '../icons';
import { TAKES_FILES } from './dropped';
import { GiveFiles, type GiveFilesProps } from './GiveFiles';
import { capital, type FileKind } from './homeFiles';

interface NewFileProps {
  kinds: FileKind[];
  /** The kind that is chosen. */
  kind: FileKind;
  onKind: (id: string) => void;
  busy: boolean;
  title: string;
  onTitle: (title: string) => void;
  onLeaveTitle: (e: FocusEvent<HTMLInputElement>) => void;
  /** Why the last one could not be made. */
  refused: string | null;
  /** Make it and open it, or say that it has no title yet. */
  onMake: (title: string, kind: string) => void;
  /** Whether that was asked for with no title, which is then said. */
  untitled: boolean;
  /** Choose a file of another program instead, for each kind that opens one. */
  onChoose: (kind: FileKind) => void;
  /** What Claude is to work from. Left out, it is not asked for. */
  giving?: Omit<GiveFilesProps, 'busy'>;
  /** What is being done for the new file. */
  doing: string | null;
  /** The file that was made although Claude was not asked. */
  made: string | null;
  onOpenMade: (href: string) => void;
}

export const UNTITLED = 'Type a title first.';

/** In a low window it can be further down in the form. */
const intoView = (at: HTMLElement | null) => at?.scrollIntoView({ block: 'nearest' });

/** A new file of any kind: its title, what it is, and one button. */
export function NewFileForm({
  kinds,
  kind,
  onKind,
  busy,
  title,
  onTitle,
  onLeaveTitle,
  refused,
  untitled,
  onMake,
  onChoose,
  giving,
  doing,
  made,
  onOpenMade,
  field,
}: NewFileProps & { field: RefObject<HTMLInputElement | null> }) {
  const make = (e: FormEvent) => {
    e.preventDefault();
    if (!title.trim()) field.current!.focus();
    onMake(title.trim(), kind.id);
  };
  const gives = !!giving?.given.files.length;
  return (
    <form className="dc-new-file" onSubmit={make} {...(giving && TAKES_FILES)}>
      <input
        ref={field}
        className="dc-field"
        aria-label="Title of the new file"
        placeholder="Title"
        maxLength={200}
        autoComplete="off"
        aria-invalid={untitled || undefined}
        value={title}
        onChange={(e) => onTitle(e.target.value)}
        onBlur={onLeaveTitle}
      />
      {kinds.length > 1 && (
        <div role="radiogroup" aria-label="Kind of file" className="dc-new-kinds">
          {kinds.map((k) => (
            <label key={k.id}>
              <input
                type="radio"
                name="kind"
                className="dc-sr-only"
                checked={k.id === kind.id}
                onChange={() => onKind(k.id)}
              />
              {k.icon}
              {capital(k.one)}
            </label>
          ))}
        </div>
      )}
      {giving && <GiveFiles {...giving} busy={busy} />}
      <Button type="submit" variant="primary" disabled={busy}>
        {gives ? `Start the ${kind.one} and ask ${THE_AI}` : `Start the ${kind.one}`}
      </Button>
      {(untitled || refused) && (
        <p key={refused} ref={intoView} role="alert">
          {untitled ? UNTITLED : refused}
        </p>
      )}
      {made && refused && !busy && (
        <Button onClick={() => onOpenMade(made)}>
          Open the {kind.one} without {THE_AI}
        </Button>
      )}
      {doing && (
        <p className="dc-give-about" role="status">
          {doing}
        </p>
      )}
      {kinds.map(
        (k) => k.brings && <ChooseButton key={k.id} kind={k} busy={busy} onChoose={onChoose} />,
      )}
    </form>
  );
}

/** The button that opens a file of another program as one of this kind. */
export const ChooseButton = ({
  kind,
  busy,
  onChoose,
}: Pick<NewFileProps, 'kind' | 'busy' | 'onChoose'>) => (
  <Button disabled={busy} onClick={() => onChoose(kind)}>
    <FileInput size={16} aria-hidden="true" />
    Open {kind.brings!.one}
  </Button>
);

/** The button for a new file, with the form under it. */
export function NewFileButton({
  open,
  onOpen,
  beside,
  ...form
}: NewFileProps & {
  open: boolean;
  onOpen: (open: boolean) => void;
  /** It is beside a field for a title alone, and leads to the rest. */
  beside?: boolean;
}) {
  const button = useRef<HTMLButtonElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  useOutsideOnlyCloses(open, content, () => onOpen(false), button);
  return (
    <Popover.Root open={open} onOpenChange={onOpen}>
      <Popover.Trigger asChild>
        {beside ? (
          <Button ref={button}>
            <FileInput size={16} aria-hidden="true" />
            Start from files
          </Button>
        ) : (
          <Button ref={button} variant="primary">
            <Plus size={16} aria-hidden="true" />
            New file
          </Button>
        )}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          ref={content}
          className="dc-menu dc-new-file-menu"
          {...(form.giving && TAKES_FILES)}
          onEscapeKeyDown={(e) => {
            if (document.activeElement?.matches('[data-holds-escape]')) e.preventDefault();
          }}
          onCloseAutoFocus={leaveToDialog}
          aria-label="New file"
          align="end"
          sideOffset={6}
          collisionPadding={8}
          onPointerDownOutside={notOutside(content, button)}
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            field.current?.focus();
          }}
        >
          <NewFileForm {...form} field={field} />
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
