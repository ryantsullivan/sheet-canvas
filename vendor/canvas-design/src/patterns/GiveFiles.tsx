import { THE_AI, THE_AI_FIRST } from '../ai';
import { useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';
import { sendsWords } from '../commands';
import { Button, IconButton } from '../components/Button';
import { Checkbox } from '../components/Controls';
import { TextArea } from '../components/TextArea';
import { FileInput, X } from '../icons';
import { LONGEST_LINE, sizeOf, type Given, type GivingFiles, type NamedFile } from './given';

/** How long after the last letter the project is looked through. */
const PAUSE = 150;

export interface GiveFilesProps {
  given: Given;
  onGiven: (given: Given) => void;
  /** Files that were chosen, which are sifted like dropped ones. */
  onAdd: (files: File[]) => void;
  onNamed: GivingFiles['onNamed'];
  /** One that was named. */
  onPick: (file: NamedFile) => void;
  /** Why some were not added. */
  problem: string | null;
  /** Files are held over the form. */
  over: boolean;
  busy: boolean;
}

/** The files for Claude to work from, in the form for a new file: dropped, chosen, or named. */
export function GiveFiles({
  given,
  onGiven,
  onAdd,
  onNamed,
  onPick,
  problem,
  over,
  busy,
}: GiveFilesProps) {
  const chooser = useRef<HTMLInputElement>(null);
  const choose = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const label = useId();
  const { files, text, keep } = given;
  const takeOut = (at: number) => {
    onGiven({ ...given, files: files.filter((_, i) => i !== at) });
    // The keys go to the one that takes its place, or to where another is chosen.
    requestAnimationFrame(() => {
      const left = [...(list.current?.querySelectorAll('button') ?? [])];
      (left[Math.min(at, left.length - 1)] ?? choose.current)?.focus();
    });
  };
  return (
    <fieldset className="dc-give" data-over={over || undefined} aria-labelledby={label}>
      <div className="dc-give-drop">
        <span id={label}>
          {over ? `Drop them for ${THE_AI} to work from` : `Drop files for ${THE_AI} to work from`}
        </span>
        <Button ref={choose} size="sm" disabled={busy} onClick={() => chooser.current!.click()}>
          <FileInput size={14} aria-hidden="true" />
          Choose files
        </Button>
        <input
          ref={chooser}
          type="file"
          multiple
          hidden
          aria-label={`Files for ${THE_AI}`}
          onChange={(e) => {
            onAdd([...(e.target.files ?? [])]);
            // The same one can be chosen again.
            e.target.value = '';
          }}
        />
        <ByName busy={busy} onNamed={onNamed} onPick={onPick} />
      </div>
      {problem && <p role="alert">{problem}</p>}
      <span className="dc-sr-only" role="status">
        {files.length > 0 &&
          `${files.length} ${files.length === 1 ? 'file' : 'files'} for ${THE_AI}`}
      </span>
      {files.length > 0 && (
        <>
          <ul ref={list} aria-label={`Files for ${THE_AI}`}>
            {files.map((file, i) => (
              <li key={file.id}>
                <div>
                  <span className="dc-give-name">{file.name}</span>{' '}
                  <span className="dc-give-about">
                    {file.bytes ? sizeOf(file.bytes.size) : 'in this project'}
                  </span>
                  {file.note && <p className="dc-give-note">{file.note}</p>}
                </div>
                <IconButton
                  label={`Take out ${file.name}`}
                  size="sm"
                  disabled={busy}
                  onClick={() => takeOut(i)}
                >
                  <X size={14} aria-hidden="true" />
                </IconButton>
              </li>
            ))}
          </ul>
          <TextArea
            className="dc-field"
            aria-label={`What ${THE_AI} should make of them`}
            placeholder={`What should ${THE_AI} make of them?`}
            rows={2}
            maxLength={LONGEST_LINE}
            readOnly={busy}
            value={text}
            onChange={(e) => onGiven({ ...given, text: e.target.value })}
            onKeyDown={(e) => {
              if (!sendsWords(e.nativeEvent)) return;
              e.preventDefault();
              e.currentTarget.form!.requestSubmit();
            }}
          />
          {files.some((f) => f.bytes) && (
            <div className="dc-give-keep">
              <Checkbox
                checked={keep}
                disabled={busy}
                onChange={(keep) => onGiven({ ...given, keep })}
              >
                Keep in the project
              </Checkbox>
              <p className="dc-give-about">
                {keep
                  ? 'The copies go in the folder “sources”, for Git to keep.'
                  : `${THE_AI_FIRST} gets copies that Git leaves out. They are removed after about 30 days, unless something may still need them.`}
              </p>
            </div>
          )}
        </>
      )}
    </fieldset>
  );
}

/** A field that finds files of the project by their names. */
function ByName({
  busy,
  onNamed,
  onPick,
}: {
  busy: boolean;
  onNamed: GivingFiles['onNamed'];
  onPick: (file: NamedFile) => void;
}) {
  const [words, setWords] = useState('');
  /** What was found, and for which words. */
  const [found, setFound] = useState<{
    words: string;
    files: NamedFile[] | null;
    cut?: boolean;
  } | null>(null);
  const [at, setAt] = useState(0);
  const list = useId();
  const search = useRef(onNamed);
  search.current = onNamed;
  const typed = words.trim();
  useEffect(() => {
    if (!typed) return setFound(null);
    let late = false;
    const show = (files: NamedFile[] | null, cut?: boolean) => {
      if (late) return;
      setFound({ words: typed, files, cut });
      setAt(0);
    };
    const look = () =>
      search.current(typed).then(
        ({ files, cut }) => show(files, cut),
        () => show(null),
      );
    const timer = setTimeout(() => void look(), PAUSE);
    return () => {
      late = true;
      clearTimeout(timer);
    };
  }, [typed]);
  const files = (typed && found?.files) || [];
  const pick = (file: NamedFile) => {
    onPick(file);
    setWords('');
  };
  const keys = (e: KeyboardEvent) => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (step && files.length) {
      e.preventDefault();
      setAt((at + step + files.length) % files.length);
    } else if (e.key === 'Enter') {
      // It picks a file, and never starts the new one.
      e.preventDefault();
      if (found?.words === typed && files[at]) pick(files[at]);
    } else if (e.key === 'Escape' && words) setWords('');
  };
  return (
    <div className="dc-give-named">
      <input
        className="dc-field"
        role="combobox"
        aria-label="A file in this project, by its name"
        aria-expanded={files.length > 0}
        aria-controls={list}
        aria-autocomplete="list"
        aria-activedescendant={files.length ? `${list}-${at}` : undefined}
        // Escape empties it first, and closes the form after that.
        data-holds-escape={words ? '' : undefined}
        placeholder="Or name a file in this project"
        autoComplete="off"
        disabled={busy}
        value={words}
        onChange={(e) => setWords(e.target.value)}
        onKeyDown={keys}
      />
      <ul id={list} role="listbox" aria-label="Files in this project" hidden={!files.length}>
        {files.map((file, i) => (
          <li
            key={file.path}
            id={`${list}-${i}`}
            role="option"
            aria-selected={i === at}
            // The keys stay in the field.
            onPointerDown={(e) => e.preventDefault()}
            onClick={() => pick(file)}
          >
            {file.path}
            {file.kind && <span className="dc-give-about"> {file.kind}</span>}
          </li>
        ))}
      </ul>
      {typed && found?.words === typed && (found.cut || !files.length) && (
        <p className="dc-give-about" role="status">
          {!found.files
            ? 'The files could not be looked through.'
            : found.cut
              ? 'Not every folder was looked through. If it is missing, drop or choose it instead.'
              : 'No file has that name.'}
        </p>
      )}
    </div>
  );
}
