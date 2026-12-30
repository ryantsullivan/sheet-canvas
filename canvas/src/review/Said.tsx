import { Fragment, type ReactNode } from 'react';

interface Props {
  text: string;
  /** Draws a plain part, with its cells as links. */
  cite: (text: string) => ReactNode;
}

const BULLET = /^\s*(?:[-*•]|\d+[.)])\s+/;

/** What Claude wrote, which can have lists, bold words and code as Markdown writes them. */
export function Said({ text, cite }: Props) {
  const blocks: { list: 'ul' | 'ol' | null; start: number; lines: string[] }[] = [];
  for (const line of text.replace(/\r/g, '').split('\n')) {
    const mark = BULLET.exec(line)?.[0];
    const list = mark ? (/\d/.test(mark) ? 'ol' : 'ul') : null;
    const last = blocks.at(-1);
    // Between two items, an empty line belongs to their list.
    if (last?.list && !line.trim()) continue;
    const words = mark ? line.slice(mark.length) : line.replace(/^#{1,6}\s+(.*)$/, '**$1**');
    if (last?.list === list) last.lines.push(words);
    else blocks.push({ list, start: parseInt(mark ?? '', 10) || 1, lines: [words] });
  }
  return blocks.map(({ list: List, start, lines }, i) => {
    if (List)
      return (
        <List key={i} className="sc-said-list" {...(List === 'ol' && start !== 1 && { start })}>
          {lines.map((line, n) => (
            <li key={n}>{spans(line, cite)}</li>
          ))}
        </List>
      );
    const words = lines.join('\n').trim();
    return words && <p key={i}>{spans(words, cite)}</p>;
  });
}

const SPAN = /(\*\*(?=\S)[^*\n]+?(?<=\S)\*\*|`[^`\n]+`)/;

const spans = (text: string, cite: Props['cite']): ReactNode[] =>
  text.split(SPAN).map((part, i) => {
    if (i % 2 === 0) return part && <Fragment key={i}>{cite(part)}</Fragment>;
    if (part.startsWith('`')) return <code key={i}>{cite(part.slice(1, -1))}</code>;
    return <strong key={i}>{cite(part.slice(2, -2))}</strong>;
  });

/** The same as one plain text, for where there is only room for its beginning. */
export const plain = (text: string): string =>
  text
    .split(SPAN)
    .map((part, i) => (i % 2 ? part.replace(/^(?:\*\*|`)|(?:\*\*|`)$/g, '') : part))
    .join('');
