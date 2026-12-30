import { useId, useState, type MouseEvent, type ReactNode } from 'react';
import { Button } from '../components/Button';
import { capital, keyOf, type FileKind } from './homeFiles';
import { Marked, type Found, type FoundFile } from './finder';

const listed = (words: string[]) =>
  words.length > 1 ? `${words.slice(0, -1).join(', ')} and ${words.at(-1)}` : words[0];

/** What a search does not say about, so that nobody takes a file for one without the words. */
export function leftOutOf({ without, leftOut }: Found, kinds: FileKind[]): string | null {
  const many = without.map((id) => kinds.find((k) => k.id === id)?.many ?? id);
  const said = [
    many.length > 0 &&
      `${capital(listed(many)!)} were not searched inside, as ${many.length > 1 ? 'their canvases are not running or need' : 'their canvas is not running or needs'} an update.`,
    leftOut > 0 &&
      `${leftOut.toLocaleString('en')} ${leftOut === 1 ? 'file was' : 'files were'} not searched to the end, as there is very much text.`,
  ];
  return said.filter(Boolean).join(' ') || null;
}

/** So many places of a file are shown at first. */
const PLACES = 3;

/** The places inside files where the words are, each a link that opens the file there. */
export function FoundInside({
  found,
  busy,
  failed,
  short,
  kinds,
  onFollow,
  head,
}: {
  found: Found | null;
  busy: boolean;
  failed: boolean;
  /** What was typed is too short to look for. */
  short: boolean;
  kinds: FileKind[];
  /** A press on a link, before the browser follows it. */
  onFollow: (e: MouseEvent, file: FoundFile, href: string) => void;
  /** The name of a file with all that can be done with it, or null for one that has a card of its own. */
  head?: (file: FoundFile) => ReactNode;
}) {
  const id = useId();
  /** The files of which every place is shown. */
  const [whole, setWhole] = useState<readonly string[]>([]);
  const files = found?.files ?? [];
  const left = found && !busy && leftOutOf(found, kinds);
  if (files.length === 0 && !left && !failed && !busy && !short) return null;
  return (
    <section className="dc-found" aria-labelledby={id} aria-busy={busy}>
      <h2 id={id}>Inside files</h2>
      {files.length > 0 && (
        <ul>
          {files.map((file) => {
            const kind = kinds.find((k) => k.id === file.kind);
            const key = keyOf(file);
            const shown = whole.includes(key) ? file.places : file.places.slice(0, PLACES);
            const behind = file.places.length - shown.length;
            return (
              <li key={key} data-about={key}>
                {head?.(file) ?? (
                  <h3>
                    {kind?.icon}
                    <span>{file.title}</span>
                    <span className="dc-file-path">{file.path}</span>
                  </h3>
                )}
                <ul>
                  {shown.map((place, i) => (
                    <li key={i}>
                      <a href={place.href} onClick={(e) => onFollow(e, file, place.href)}>
                        {place.words && <strong>{capital(place.words)}</strong>}
                        <span>
                          <Marked parts={place.parts} />
                        </span>
                      </a>
                    </li>
                  ))}
                </ul>
                {behind > 0 && (
                  <Button
                    size="sm"
                    onClick={(e) => {
                      // The button goes, so the keys go to the first of the places that come.
                      const list = e.currentTarget.previousElementSibling!;
                      setWhole([...whole, key]);
                      requestAnimationFrame(() =>
                        list.children[PLACES]?.querySelector('a')?.focus({ preventScroll: true }),
                      );
                    }}
                  >
                    Show {behind} more {behind === 1 ? 'place' : 'places'}
                  </Button>
                )}
                {behind === 0 && file.more > 0 && (
                  <p>
                    {file.more.toLocaleString('en')} more {file.more === 1 ? 'place' : 'places'} in
                    this {kind?.one ?? 'file'}
                  </p>
                )}
              </li>
            );
          })}
        </ul>
      )}
      <p role="status">
        {[
          busy && files.length === 0 && 'Searching…',
          short && 'Type another letter to search inside files too.',
          failed && 'What is inside the files could not be searched. It is tried again by itself.',
          found &&
            found.more > 0 &&
            `${found.more.toLocaleString('en')} more ${found.more === 1 ? 'file has' : 'files have'} these words. Type another word to narrow it down.`,
          left,
        ]
          .filter(Boolean)
          .join(' ')}
      </p>
    </section>
  );
}
