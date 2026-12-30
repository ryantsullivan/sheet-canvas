// A new file that Claude was asked to write a first version of: how that stands, on the file's own page.
import { THE_AI } from '../ai';
import { useEffect, useRef, useState } from 'react';
import { Button, IconButton } from '../components/Button';
import { X } from '../icons';
import { Stands, inWords, type Ask } from './AskClaude';

const KEY = 'dc-first-versions';
const SOON = 1500;
const LATER = 5000;

interface Begun {
  id: string;
  kind: string;
  path: string;
}

/** The requests for a first version that were sent from this tab, by the page of all files. */
export const begun = {
  all(): Begun[] {
    try {
      const all: unknown = JSON.parse(sessionStorage.getItem(KEY) ?? '[]');
      return Array.isArray(all) ? (all as Begun[]) : [];
    } catch {
      return [];
    }
  },
  keep(one: Begun): void {
    write([...begun.all().slice(-20), one]);
  },
  forget(id: string): void {
    write(begun.all().filter((one) => one.id !== id));
  },
};
function write(all: Begun[]) {
  try {
    sessionStorage.setItem(KEY, JSON.stringify(all));
  } catch {
    // Without storage, the page of all files still says how it stands.
  }
}

/** The one for the file that this page shows, which its address names. */
function here(): Begun | undefined {
  const named = new Set(new URLSearchParams(location.search).values());
  return begun
    .all()
    .findLast(({ kind, path }) => named.has(`${kind}:${path}`) || isOnPage(kind, path, named));
}
/** Some kinds have the path alone in their address. */
const isOnPage = (kind: string, path: string, named: Set<string>) =>
  named.has(path) && location.pathname.startsWith(`/k/${kind}/`);

/** Says on the page of a new file whether Claude works on it. `CanvasShell` has it, so no canvas needs to. */
export function FirstVersion() {
  const [mine, setMine] = useState(here);
  const [ask, setAsk] = useState<Ask | null>(null);
  const [said, setSaid] = useState<string | null>(null);
  const hurry = useRef(() => {});
  const id = mine?.id;
  // A canvas can go to another file without loading its page again.
  useEffect(() => {
    const { navigation } = window as { navigation?: EventTarget };
    const moved = () => setMine(here());
    navigation?.addEventListener('currententrychange', moved);
    addEventListener('popstate', moved);
    return () => {
      navigation?.removeEventListener('currententrychange', moved);
      removeEventListener('popstate', moved);
    };
  }, []);
  useEffect(() => {
    if (!id) return;
    let closed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const look = async () => {
      clearTimeout(timer);
      let rest = LATER;
      try {
        const response = await fetch('/api/home/asks', { cache: 'no-store' });
        const { asks } = (await response.json()) as { asks: Ask[] };
        const now = asks.find((one) => one.id === id);
        if (closed) return;
        setAsk(now ?? null);
        // Taken back, closed or answered, there is no more to hear.
        if (!now) begun.forget(id);
        if (!now || now.state === 'answered') return;
        if (now.state === 'waiting' || now.state === 'seen') rest = SOON;
      } catch {
        // The canvas says itself that it has stopped. This goes on once it is back.
      }
      clearTimeout(timer);
      if (!closed) timer = setTimeout(() => void look(), rest);
    };
    hurry.current = () => void look();
    void look();
    return () => {
      closed = true;
      clearTimeout(timer);
    };
  }, [id]);
  if (!mine || ask?.id !== mine.id) return null;
  const again = async () => {
    try {
      const response = await fetch('/api/home/ask/again', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ id: ask.id }),
      });
      setSaid(response.ok ? null : await response.text());
    } catch {
      setSaid('It was not sent: the canvas has stopped.');
    }
    hurry.current();
  };
  const copy = () =>
    navigator.clipboard.writeText(inWords(ask)).then(
      () => setSaid('Copied. Paste it in Claude Code.'),
      () => setSaid('It could not be copied. It is on the page of all files too.'),
    );
  const count = ask.files?.length ?? 0;
  return (
    <section className="dc-first-version" aria-label={`First version by ${THE_AI}`}>
      <div>
        <p>
          <strong>
            A first version
            {count > 0 && ` from ${count} ${count === 1 ? 'file' : 'files'}`}
          </strong>
        </p>
        <Stands ask={ask} working="It is working on this file now." />
        {said && <p role="status">{said}</p>}
      </div>
      <div className="dc-ask-acts">
        {ask.state === 'away' && (
          <Button size="sm" onClick={() => void copy()}>
            Copy
          </Button>
        )}
        {(ask.state === 'left' || ask.state === 'stopped') && (
          <Button size="sm" onClick={() => void again()}>
            Ask again
          </Button>
        )}
        <IconButton
          label="Close"
          size="sm"
          onClick={() => {
            begun.forget(mine.id);
            setMine(undefined);
          }}
        >
          <X size={16} aria-hidden="true" />
        </IconButton>
      </div>
    </section>
  );
}
