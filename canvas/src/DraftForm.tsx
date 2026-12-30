import { useEffect, useRef, useState, type DragEvent } from 'react';
import {
  Button,
  Checkbox,
  IconButton,
  Kbd,
  sendsWords,
  TextArea,
  THE_AI,
  THE_AI_FIRST,
} from '@canvas/design';
import { FileInput, X } from '@canvas/design/icons';
import type { DraftAsk } from './live/drafts';
import type { Keeper } from './words';

/** As the engine has them. */
const LONGEST = 4000;
const MOST = 20;
const LARGEST = 50 * 2 ** 20;
/** Where the words are kept until they are sent. */
const WORDS = 'workbook';

const isSame = (a: File, b: File) =>
  a.name === b.name && a.size === b.size && a.lastModified === b.lastModified;

/** Those that can be added to the ones that are there, and why others are not. */
function sift(there: File[], more: File[]): { files: File[]; why: string | null } {
  const files = [...there];
  const why: string[] = [];
  for (const file of more) {
    if (files.some((other) => isSame(other, file))) continue;
    if (file.size > LARGEST) why.push(`${file.name} is larger than 50 MB, so it was not added.`);
    else if (files.length >= MOST) {
      why.push(`${THE_AI_FIRST} gets up to ${MOST} files at once, so not all were added.`);
      break;
    } else files.push(file);
  }
  return { files, why: why.join(' ') || null };
}

/** What the person needs of the whole workbook, for Claude to draft it, with files to work from. */
export function DraftForm({
  words,
  isEmpty,
  onSend,
  onClose,
}: {
  words: Keeper;
  isEmpty: () => boolean;
  onSend: (ask: DraftAsk, say: (doing: string) => void) => Promise<void>;
  /** Whether Claude was asked. */
  onClose: (asked: boolean) => void;
}) {
  const [text, setText] = useState(words.written(WORDS));
  const [files, setFiles] = useState<File[]>([]);
  const [keep, setKeep] = useState(false);
  const [doing, setDoing] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [over, setOver] = useState(false);
  const field = useRef<HTMLTextAreaElement>(null);
  const chooser = useRef<HTMLInputElement>(null);
  const busy = doing !== null;
  useEffect(() => field.current?.focus(), []);
  const add = (more: File[]) => {
    const { files: all, why } = sift(files, more);
    setFiles(all);
    setProblem(why);
  };
  const send = async () => {
    if (busy) return;
    if (!text.trim() && !files.length) {
      setProblem(`Say what you need, or give ${THE_AI} files to work from.`);
      field.current?.focus();
      return;
    }
    setProblem(null);
    setDoing(`Asking ${THE_AI}`);
    try {
      await onSend({ text, files, keep, isEmpty: isEmpty() }, setDoing);
      words.write(WORDS, '');
      onClose(true);
    } catch (why) {
      setDoing(null);
      setProblem(why instanceof Error ? why.message : String(why));
      field.current?.focus();
    }
  };
  const hold = (e: DragEvent) => {
    if (busy || !e.dataTransfer.types.includes('Files')) return;
    e.preventDefault();
    setOver(true);
  };
  return (
    <section
      className="sc-draft"
      aria-labelledby="sc-draft-title"
      data-over={over || undefined}
      onDragEnter={hold}
      onDragOver={hold}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setOver(false);
      }}
      onDrop={(e) => {
        if (!over) return;
        e.preventDefault();
        setOver(false);
        add([...e.dataTransfer.files]);
      }}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || busy) return;
        e.stopPropagation();
        onClose(false);
      }}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void send();
        }}
      >
        <h2 id="sc-draft-title">What do you need?</h2>
        <TextArea
          ref={field}
          className="dc-field"
          aria-labelledby="sc-draft-title"
          placeholder="A budget for two vans over three years, with fuel, insurance and what each van costs a month"
          rows={3}
          maxLength={LONGEST}
          readOnly={busy}
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            words.write(WORDS, e.target.value);
          }}
          onKeyDown={(e) => {
            if (!sendsWords(e.nativeEvent)) return;
            e.preventDefault();
            void send();
          }}
        />
        {files.length > 0 && (
          <>
            <ul aria-label={`Files for ${THE_AI}`}>
              {files.map((file) => (
                <li key={`${file.name} ${file.size} ${file.lastModified}`}>
                  <span>{file.name}</span>
                  <IconButton
                    label={`Take out ${file.name}`}
                    size="sm"
                    disabled={busy}
                    onClick={() => {
                      setFiles(files.filter((other) => other !== file));
                      field.current?.focus();
                    }}
                  >
                    <X size={14} aria-hidden="true" />
                  </IconButton>
                </li>
              ))}
            </ul>
            <div className="sc-draft-keep">
              <Checkbox checked={keep} disabled={busy} onChange={setKeep}>
                Keep in the project
              </Checkbox>
              <p>
                {keep
                  ? 'The copies go in the folder “sources”, for Git to keep.'
                  : `${THE_AI_FIRST} gets copies that Git leaves out. They are removed after about 30 days, unless something may still need them.`}
              </p>
            </div>
          </>
        )}
        {problem && (
          <p role="alert" key={problem}>
            {problem}
          </p>
        )}
        <div className="sc-draft-acts">
          <Button size="sm" disabled={busy} onClick={() => chooser.current?.click()}>
            <FileInput size={14} aria-hidden="true" />
            Add files
          </Button>
          <span role="status">
            {doing ? `${doing}…` : over ? `Drop them for ${THE_AI} to work from` : ''}
          </span>
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => onClose(false)}>
            Back
          </Button>
          <Button type="submit" size="sm" variant="primary" disabled={busy}>
            Draft the workbook <Kbd keys="Mod-Enter" />
          </Button>
        </div>
        <input
          ref={chooser}
          type="file"
          multiple
          hidden
          aria-label={`Files for ${THE_AI} to work from`}
          onChange={(e) => {
            add([...(e.currentTarget.files ?? [])]);
            // The same one can be chosen again.
            e.currentTarget.value = '';
          }}
        />
      </form>
    </section>
  );
}
