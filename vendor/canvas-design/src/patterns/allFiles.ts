import { useEffect, useState } from 'react';

/**
 * Where "All files" leads: the home page of every kind of file, as the engine says. Until it has
 * answered, and where the engine that has the project's address is too old to have one, that is `own`,
 * the canvas's own list. Give it to `TitleField` as `homeHref`.
 *
 * A second session of a canvas has an address of its own, and its way to all files leads to the first
 * one's, which may come and go. So it is asked again each time the person comes back to the page.
 */
export function useAllFiles(own = './'): string {
  const [href, setHref] = useState(own);
  useEffect(() => {
    let closed = false;
    const ask = async () => {
      let response;
      try {
        response = await fetch('/api/home/where', { cache: 'no-store' });
      } catch {
        // The engine has stopped for now, which changes nothing about where the files are.
        return;
      }
      // An older engine answers with its page.
      const said = response.ok
        ? ((await response.json().catch(() => null)) as { href?: string } | null)
        : null;
      if (!closed) setHref(said?.href ?? own);
    };
    void ask();
    addEventListener('focus', ask);
    return () => {
      closed = true;
      removeEventListener('focus', ask);
    };
  }, [own]);
  return href;
}
