// A Vite plugin that puts a built page into one HTML file, for a page that can load nothing: a view
// inside a conversation, or a file that somebody opens from a disk.
import type { Plugin } from 'vite';

export interface OneFile {
  /** What the file is called in the build's folder. */
  name: string;
  /** Changes the styles before they go in, such as to leave out fonts that the page has no text in. */
  styles?: (css: string) => string;
  /** Changes the page once everything else is in it. */
  page?: (html: string) => string;
}

/** What a build needs for {@link oneFile}: everything inline, in one script and one style sheet. */
export const ONE_FILE_BUILD = {
  assetsInlineLimit: Number.MAX_SAFE_INTEGER,
  cssCodeSplit: false,
  modulePreload: false,
  rolldownOptions: { output: { codeSplitting: false } },
} as const;

/**
 * A script as it can stand in a page. An end tag in a string would end the element, and after `<!--` a
 * start tag would keep the real end from being one. Both escapes mean the same in strings, templates and
 * all regular expressions. Only `String.raw` would see them.
 */
export function inlined(script: string): string {
  const closed = script.replace(/<\/(script)(?=[\s/>])/gi, '<\\/$1');
  if (!closed.includes('<!--')) return closed;
  return closed.replace(/<(script)(?=[\s/>])/gi, '\\x3C$1');
}

export function oneFile({ name, styles = (css) => css, page = (html) => html }: OneFile): Plugin {
  return {
    name: 'one-file',
    enforce: 'post',
    generateBundle(_, bundle) {
      const index = bundle['index.html'];
      if (index?.type !== 'asset') throw new Error('There is no page to put things into.');
      let script: string | undefined;
      let css = '';
      for (const [file, part] of Object.entries(bundle)) {
        if (part === index) continue;
        if (part.type === 'chunk') {
          // They would load each other from files that are not there.
          if (script !== undefined) throw new Error('The page has more than one script.');
          script = part.code;
        } else if (file.endsWith('.css')) css += String(part.source);
        else throw new Error(`${file} would not be in the file.`);
        delete bundle[file];
      }
      script = inlined(script ?? '');
      let html = String(index.source);
      const parts: [RegExp, string][] = [
        [/<script type="module"[^>]*><\/script>/, ''],
        [/<link rel="stylesheet"[^>]*>/, `<style>${styles(css)}</style>`],
        [/<\/body>/, `<script type="module">${script}</script></body>`],
      ];
      for (const [where, what] of parts) {
        if (!where.test(html)) throw new Error(`The page has no ${where}.`);
        html = html.replace(where, () => what);
      }
      index.fileName = name;
      index.source = page(html);
    },
  };
}
