/** Words that say nothing about which command is meant. */
const FILLER = new Set(['a', 'an', 'as', 'for', 'in', 'my', 'of', 'on', 'the', 'to']);

/** Letters that are not one with a mark, as people type them without them on their keyboard. */
const AS_TYPED: Record<string, string> = {
  ß: 'ss',
  æ: 'ae',
  œ: 'oe',
  ø: 'o',
  ł: 'l',
  đ: 'd',
  ı: 'i',
  ς: 'σ',
};

/**
 * An apostrophe is left out: "claudes" is typed for "Claude’s". Accents make no difference, and neither
 * does the comma in 1,150. The engine compares text in the same way (`folded` in its `found.rs`).
 */
const wordsIn = (text: string): string[] =>
  text
    .toLowerCase()
    .normalize('NFD')
    .replace(/['’]|[\u0300-\u036f]/g, '')
    .normalize('NFC')
    .replace(/[ßæœøłđıς]/g, (letter) => AS_TYPED[letter]!)
    .replace(/(\d),(?=\d{3}(?!\d))/g, '$1')
    .match(/[\p{L}\p{N}%]+/gu) ?? [];

/** The words of a text, and all of it as one: people type "fullscreen" too. */
const forms = (text: string) => [...wordsIn(text), wordsIn(text).join('')];

/**
 * How well a command fits what was typed, from 0 to 1. Every word typed has to begin a word of its
 * name or of the words it can be looked for by, and its name counts for more: letters that only
 * happen to come in the same order are no match.
 */
export function matching(title: string, typed: string, keywords: string[] = []): number {
  const name = forms(title);
  const run = name.at(-1)!;
  // A keyword can follow the name too: "textbox" is Text, which is also looked for as a box.
  const other = keywords.flatMap((k) => [...forms(k), run + wordsIn(k).join('')]);
  const fit = (word: string): number => {
    if (name.includes(word)) return 1;
    if (name.some((n) => n.startsWith(word))) return 0.8;
    return other.some((n) => n.startsWith(word)) ? 0.4 : 0;
  };
  const all = wordsIn(typed);
  const asked = all.filter((w) => !FILLER.has(w) || fit(w) > 0);
  const fits = asked.map(fit);
  if (fits.length === 0 || fits.includes(0)) return 0;
  const first = name[0]!.startsWith(asked[0]!) ? 0.1 : 0;
  // Over every word typed, so "zoom to" finds "Zoom to fit" before "Zoom in". Of two that fit alike,
  // the shorter name is nearer to what was typed.
  const total = fits.reduce((sum, n) => sum + n, 0);
  return (total / all.length) * 0.8 + first + 0.1 / name.length;
}

/** Whether the name itself has every word typed, small ones too: "save as" is not in "Show saved directions". */
export function inName(title: string, typed: string): boolean {
  const name = forms(title);
  return wordsIn(typed).every((word) => name.some((n) => n.startsWith(word)));
}
