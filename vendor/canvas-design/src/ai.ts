// What the AI is called on the page. The word stands here alone, so that it can change again in one place:
// the engine has it in `ai.rs` and the check of the bar in `plugin/bar-check.mjs`, and a test holds the three
// together. "Claude Code" is the app that a canvas runs in, and keeps its name.

/** Its name: on a button, and as the author of a comment or a suggestion. */
export const AI = 'AI';
/** The same inside a sentence, and at the start of one. */
export const THE_AI = 'the AI';
export const THE_AI_FIRST = 'The AI';
/** What a person types in a comment to ask it. */
export const AI_TAG = '@ai';

/** The commands of the AI that every canvas has, in the words that all of them use. */
export const AI_COMMANDS = {
  ask: `Ask ${AI}`,
  undo: `Undo ${THE_AI}’s last change`,
  redo: `Redo ${THE_AI}’s last change`,
} as const;

/** What it was called before, which files of that time still say. */
const FORMER = 'Claude';
/** Not in an address or the name of a package, such as `@ai/kit`, `@ai-kit` and `@ai.example`. */
const TAG = /(?<![\p{L}\p{N}_])@(?:ai|claude)(?![/.-]?[\p{L}\p{N}_])/iu;

/** Whether a comment asks the AI: its tag as a word of its own, in any case, or the tag of older files. */
export const asksAi = (text: string): boolean => TAG.test(text);

/** The tags in a text, for drawing them as mentions. */
export const aiTags = (): RegExp => new RegExp(TAG.source, 'giu');

/** The author to show for something the AI made, also when its file has the name from before. */
export const aiName = (name?: string | null): string => (!name || name === FORMER ? AI : name);

/** The name to show for whoever made something. A person who is called Claude keeps their name. */
export const authorName = ({ name, kind }: { name: string; kind?: string }): string =>
  kind === 'claude' ? aiName(name) : name;
