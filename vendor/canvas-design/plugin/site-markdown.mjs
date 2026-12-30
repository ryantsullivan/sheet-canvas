// @ts-check
/**
 * The Markdown that the READMEs of the canvases use, as HTML: paragraphs, lists, tables, code, and links to the
 * web. Links to files of a repository keep their words and lose the link, since a site does not hold the file.
 */

/** @param {string} text */
export const escape = (text) =>
  text.replace(
    /[&<>"]/g,
    (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c] ?? c,
  );

/** Keys to press, which are no code: `Ctrl K`, `Shift+F10`, `W`. */
const KEYS = /^((Ctrl|Alt|Shift|Cmd|Option)[ +].+|Enter|Escape|Tab|F\d+|[A-Z]|[\][=,.0-])$/;

/** The code of a part between backticks. @param {string} words */
const coded = (words) => {
  const tag = KEYS.test(words) ? 'kbd' : 'code';
  return `<${tag}>${escape(words)}</${tag}>`;
};

/** Words within a line. Code is set aside first, so that nothing in it is read as Markdown. @param {string} text */
export const inline = (text) => {
  /** @type {string[]} */
  const codes = [];
  return escape(
    text.replace(/`([^`]+)`/g, (_, /** @type {string} */ words) => `\0${codes.push(words) - 1}\0`),
  )
    .replace(/\[([^\]]*)\]\((https:[^)\s]+)\)/g, '<a href="$2">$1</a>')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/\*\*(.+?)\*\*/g, '<strong>$1</strong>')
    .replace(/\0(\d+)\0/g, (_, n) => coded(codes[Number(n)] ?? ''));
};

const FENCE = /^```(\w*)\s*$/;
const ITEM = /^(?:([-*])|\d+\.) +/;

/** The cells of a line of a table. @param {string} line */
const cells = (line) =>
  line
    .trim()
    .replace(/^\||\|$/g, '')
    .split(/(?<!\\)\|/)
    .map((cell) => cell.trim().replaceAll('\\|', '|'));

/** Keeps each word of the code in a cell on one line, so that a command is not cut at its hyphen. @param {string} html */
const whole = (html) =>
  html.replace(
    /<code>(.*?)<\/code>/g,
    (_, /** @type {string} */ words) =>
      `<code>${words
        .split(' ')
        .map((word) => `<span class="word">${word}</span>`)
        .join(' ')}</code>`,
  );

/** @param {string[]} head @param {string[][]} rows */
export const table = (head, rows) =>
  `<table><thead><tr>${head.map((h) => `<th scope="col">${inline(h)}</th>`).join('')}</tr></thead><tbody>${rows
    .map(
      (row) =>
        `<tr>${row.map((c, n) => `<td>${n ? inline(c) : whole(inline(c))}</td>`).join('')}</tr>`,
    )
    .join('')}</tbody></table>`;

/** @param {string} text */
export const code = (text) =>
  `<div class="code"><pre tabindex="0"><code>${escape(text)}</code></pre></div>`;

/** Blocks. Pictures are left out: a page places them itself. @param {string} source @returns {string} */
export function markdown(source) {
  const lines = source.split('\n');
  /** @type {string[]} */
  const out = [];
  let i = 0;
  const at = () => lines[i] ?? '';
  while (i < lines.length) {
    const line = at();
    if (!line.trim() || /^!\[/.test(line) || /^<!--/.test(line)) {
      i++;
    } else if (FENCE.test(line)) {
      const body = [];
      for (i++; i < lines.length && !FENCE.test(at()); i++) body.push(at());
      i++;
      out.push(code(body.join('\n')));
    } else if (/^#{3,6} /.test(line)) {
      out.push(`<h4>${inline(line.replace(/^#+ /, ''))}</h4>`);
      i++;
    } else if (/^\|/.test(line)) {
      const rows = [];
      for (; i < lines.length && /^\|/.test(at()); i++) rows.push(cells(at()));
      out.push(table(rows[0] ?? [], rows.slice(2)));
    } else if (ITEM.test(line)) {
      const tag = /^[-*]/.test(line) ? 'ul' : 'ol';
      const items = [];
      while (i < lines.length && ITEM.test(at())) {
        const indent = ITEM.exec(at())?.[0].length ?? 0;
        const body = [at().slice(indent)];
        for (i++; i < lines.length && (/^ {2,}\S/.test(at()) || !at().trim()); i++)
          body.push(at().slice(Math.min(indent, at().length - at().trimStart().length)));
        const html = markdown(body.join('\n').trimEnd());
        items.push(`<li>${html.replace(/^<p>([^]*?)<\/p>/, '$1')}</li>`);
      }
      out.push(`<${tag}>${items.join('')}</${tag}>`);
    } else {
      const words = [];
      for (
        ;
        i < lines.length &&
        at().trim() &&
        !FENCE.test(at()) &&
        !/^(\||!\[|#{2,6} |[-*] )/.test(at());
        i++
      )
        words.push(at().trim());
      if (!words.length) {
        words.push(line);
        i++;
      }
      out.push(`<p>${inline(words.join(' '))}</p>`);
    }
  }
  return out.join('\n');
}
