import { useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { Button } from '../components/Button';
import { Select } from '../components/Controls';
import { matching } from '../matching';
import { called, capital, keyOf, type FileKind, type HomeFile } from './homeFiles';
import type { FilePart, PartLook, Placing } from './links';
import { FileDialog } from './UsedIn';

/** How many files are offered at once. The others are found by typing. */
const OFFERED = 50;

const why = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Places a live block of a file in another one: what it shows, and in which file. */
export function PlaceInDialog({
  file,
  into,
  kindOf,
  placing,
  onClose,
}: {
  file: HomeFile;
  /** The files that can hold it, the last changed first. */
  into: HomeFile[];
  kindOf: (id?: string) => FileKind;
  placing: Placing;
  onClose: () => void;
}) {
  const [parts, setParts] = useState<FilePart[] | null>(null);
  const [view, setView] = useState<string>();
  const [look, setLook] = useState<PartLook | null>(null);
  const [query, setQuery] = useState('');
  const [chosen, setChosen] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const search = useRef<HTMLInputElement>(null);
  // It is about the file as it was when it was asked for, whatever the list says since.
  const [asked] = useState(() => ({ file, placing }));

  useEffect(() => {
    let gone = false;
    asked.placing.parts(asked.file).then(
      (parts) => {
        if (gone) return;
        setParts(parts);
        setView(parts[0]?.view);
      },
      (e: unknown) => {
        if (gone) return;
        setParts([]);
        setLook({ problem: why(e) });
      },
    );
    return () => {
      gone = true;
    };
  }, [asked]);
  useEffect(() => {
    if (!parts) return;
    let gone = false;
    setLook((had) => (had && 'problem' in had && parts.length === 0 ? had : null));
    asked.placing.look(asked.file, view).then(
      (look) => gone || setLook(look),
      (e: unknown) => gone || setLook({ problem: why(e) }),
    );
    return () => {
      gone = true;
    };
  }, [asked, parts, view]);

  const found = useMemo(() => {
    const typed = query.trim();
    const words = ({ kind, path }: HomeFile) => [path, kindOf(kind).one, kindOf(kind).many];
    return typed ? into.filter((f) => matching(f.title, typed, words(f)) > 0) : into;
  }, [into, query, kindOf]);
  const offered = found.slice(0, OFFERED);
  // What was chosen counts only while it can be seen.
  const target =
    offered.find((f) => keyOf(f) === chosen) ?? (query.trim() ? offered[0] : undefined);
  /** Two parts can have one title, such as a sheet and what is published of it. */
  const nameOf = ({ view, title }: FilePart) =>
    parts!.filter((p) => p.title === title).length > 1 ? `${title} (${view})` : title;
  const problem = look && 'problem' in look ? look.problem : null;

  const place = async (e: FormEvent) => {
    e.preventDefault();
    if (!target || problem || !parts || busy) return;
    setBusy(true);
    setFailed(null);
    try {
      // The page goes to the other file, and until it has gone a second press places nothing more.
      await placing.place(asked.file, view, target);
    } catch (e) {
      setFailed(why(e));
      setBusy(false);
    }
  };
  return (
    <FileDialog
      title={`Place ${called(file)} in another file`}
      className="dc-place"
      first={search}
      onClose={onClose}
    >
      <form onSubmit={(e) => void place(e)}>
        <div className="dc-dialog-body">
          <div className="dc-place-part">
            {parts && parts.length > 1 && (
              <Select
                label="What to show"
                value={view ?? ''}
                options={parts.map((p) => [p.view, nameOf(p)])}
                onChange={setView}
              />
            )}
            <div className="dc-place-look" role="status">
              {problem ? (
                <p>{problem}</p>
              ) : look && 'picture' in look ? (
                <img src={look.picture} alt="What the other file will show" />
              ) : (
                <p>Drawing it…</p>
              )}
            </div>
          </div>
          <div className="dc-place-into">
            <input
              ref={search}
              type="search"
              className="dc-field"
              aria-label="Search for the file to place it in"
              placeholder="Which file?"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            {offered.length > 0 ? (
              <div role="radiogroup" aria-label="File to place it in" className="dc-place-files">
                {offered.map((f) => {
                  const { one, icon } = kindOf(f.kind);
                  return (
                    <label key={keyOf(f)}>
                      <input
                        type="radio"
                        name="into"
                        className="dc-sr-only"
                        checked={f === target}
                        onChange={() => setChosen(keyOf(f))}
                      />
                      {icon}
                      <span>
                        <strong>{f.title}</strong>
                        <span className="dc-file-path">
                          {capital(one)}, {f.path}
                        </span>
                      </span>
                    </label>
                  );
                })}
                {found.length > offered.length && (
                  <p>Type to find {(found.length - offered.length).toLocaleString('en')} more.</p>
                )}
              </div>
            ) : (
              <p>No file that can show it matches.</p>
            )}
            {!problem && (
              <p>
                It goes at the end of that file as a live block
                {/* A clip is shown in the version that was chosen, so that it never changes by itself. */}
                {file.kind === 'motion'
                  ? ', in the version chosen here.'
                  : `, which changes when ${called(file)} does.`}
              </p>
            )}
          </div>
        </div>
        <footer className="dc-dialog-footer">
          {failed && <p role="alert">{failed}</p>}
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={!target || !parts || !!problem || busy}>
            Place and open
          </Button>
        </footer>
      </form>
    </FileDialog>
  );
}
