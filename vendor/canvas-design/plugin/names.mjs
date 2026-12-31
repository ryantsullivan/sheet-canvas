// @ts-check
/**
 * Finds names that must never appear in a canvas's repository. The list comes from the variable
 * FORBIDDEN_TERMS, which CI fills from a secret. Each line has one name, or the SHA-256 of its words in lower case
 * with a space between them, eight words at most. A line that begins with `#` is a note. A repository that is
 * private can keep the hashes in `scripts/names.sha256` instead. A short name is easily guessed from its hash, so a
 * public one must not.
 *
 *   node scripts/plugin.mjs names                                 every tracked file, its path too
 *   git log --format=%B | node scripts/plugin.mjs names --stdin   commit messages, or a pull request's text
 *   node plugin/names.mjs [<repository>] [--stdin]                the same, for a repository without that script
 *
 * It never passes on a list that it cannot read, or that holds no name. Without any list it fails on GitHub, where
 * only a pull request from a fork gets no secrets, and elsewhere with `--require-list`.
 *
 * No name is printed. On GitHub, where anyone may read the log, it does not say where a name is either.
 *
 * Words are runs of letters and digits, so `a-b`, `a_b` and `A B` are the same two words. A run is read three
 * ways: whole, split where a capital follows a small letter or a digit (`aB`), and split at every change between
 * capitals, small letters and digits (`ABCar`, `ab2`). A name is found as whole words, however they are joined.
 */
import { execFileSync } from 'node:child_process';
import { hash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** Vendored code is checked in its own repository. */
const LEFT = [
  /^vendor\//,
  /(^|\/)(Cargo\.lock|pnpm-lock\.yaml|names\.sha256)$/,
  /\.(png|jpe?g|gif|webp|ico|woff2?|ttf|otf|pptx|xlsx|parquet|wasm|mp4)$/,
];

const NOTICES = /(^|\/)THIRD-PARTY-NOTICES\.txt$/;

const RUN = /[\p{L}\p{N}]+/gu;
/** Where a word ends inside a run. */
const AT_CAPITALS = /(?<=[\p{Ll}\p{N}])(?=\p{Lu})/u;
const AT_CHANGES =
  /(?<=\p{Ll})(?=\p{Lu})|(?<=\p{Lu})(?=\p{Lu}\p{Ll})|(?<=\p{L})(?=\p{N})|(?<=\p{N})(?=\p{L})/u;

/** @param {string} text */
const wordsOf = (text) =>
  (text.match(RUN) ?? []).flatMap((run) =>
    run.split(AT_CAPITALS).map((word) => word.toLowerCase()),
  );

/** How many words a name may be split into when the list has it as fewer. */
const MOST_PARTS = 4;
/** How many words a name can have when only its hash is known, which does not tell. */
const MOST_HASHED = 8;
/** A shorter name is not looked for across words, where it would turn up by chance. */
const SHORTEST_SPLIT = 5;

/**
 * Whether words that follow one another are a name. They are given with a space between them and without, with
 * how many they are. `joins` says whether they may also be one word that was split.
 * @typedef {(spaced: string, joined: string, count: number, joins: boolean) => boolean} IsName
 */

const HASH = /^[0-9a-f]{64}$/i;

/**
 * Reads a list of names and hashes and one of hashes alone, each with a line for each name. A line that begins with
 * `#` is a note. There is nothing to check when both are empty. A line that would never find anything is an error,
 * which gives its number and not what it says.
 * @param {string} list
 * @param {string} [hashList]
 * @returns {{ isName: IsName, longest: number } | undefined}
 */
export function readNames(list, hashList = '') {
  /** @type {Map<string, number>} */
  const names = new Map();
  const hashed = new Set();
  /** @param {string} text */
  const linesOf = (text) =>
    [...text.split('\n').entries()]
      .map(([i, line]) => ({ at: i + 1, line: line.trim() }))
      .filter(({ line }) => line && !line.startsWith('#'));
  for (const { at, line } of linesOf(list)) {
    const words = wordsOf(line);
    if (HASH.test(line)) hashed.add(line.toLowerCase());
    // A hash with something beside it or cut short, or names in a row, would be read as one name that no text has.
    else if (!words.length || words.length > MOST_HASHED || /[0-9a-f]{40}|[,;\\]/i.test(line)) {
      throw new Error(`Line ${at} of the list of names is neither one name nor one SHA-256.`);
    } else names.set(words.join(''), words.length);
  }
  for (const { at, line } of linesOf(hashList)) {
    if (!HASH.test(line)) {
      throw new Error(`Line ${at} of the hashed names is not a SHA-256 in hexadecimal digits.`);
    }
    hashed.add(line.toLowerCase());
  }
  if (!names.size && !hashed.size) return undefined;
  /** @type {Map<string, boolean>} */
  const known = new Map();
  /** Only single words are remembered: a large repository has more runs of words than a map can hold. */
  const isHashed = (/** @type {string} */ text, /** @type {boolean} */ single) => {
    if (!hashed.size) return false;
    let is = known.get(text);
    if (is === undefined) {
      is = hashed.has(hash('sha256', text));
      if (single) known.set(text, is);
    }
    return is;
  };
  /** @type {IsName} */
  const isName = (spaced, joined, count, joins) => {
    if (names.get(joined) === count || isHashed(spaced, count === 1)) return true;
    if (count === 1) return names.has(joined);
    return (
      joins && joined.length >= SHORTEST_SPLIT && (names.has(joined) || isHashed(joined, false))
    );
  };
  return { isName, longest: Math.max(hashed.size ? MOST_HASHED : MOST_PARTS, ...names.values()) };
}

/**
 * The numbers of the lines where a name starts, from 1. Words are taken across the ends of lines, so a name
 * of two words is found where it is wrapped.
 *
 * In `code` that was minified, `a.b(c)` and `aB2` spell short names by chance. There words make one name only
 * across spaces, dashes and underscores, and a part of a run counts only when it is not short.
 * @param {string} text
 * @param {NonNullable<ReturnType<typeof readNames>>} names
 * @param {{ code?: boolean }} [options]
 * @returns {number[]}
 */
export function findLines(text, names, { code = false } = {}) {
  // In source code the `n` of a `\\n` is no part of the word after it. In a path it can be, so both are read.
  const texts = [...new Set([text, text.replace(/\\[a-z]/g, ' ')])];
  const lines = texts.flatMap((each) =>
    [undefined, AT_CAPITALS, AT_CHANGES].flatMap((ends) => search(each, names, ends, code)),
  );
  return [...new Set(lines)].sort((a, b) => a - b);
}

/**
 * @param {string} text
 * @param {NonNullable<ReturnType<typeof readNames>>} names
 * @param {RegExp | undefined} ends where a word ends inside a run, or nowhere
 * @param {boolean} code
 */
function search(text, { isName, longest }, ends, code) {
  /** @type {{ word: string, line: number, joins: boolean, part: boolean }[]} */
  const words = [];
  let line = 1;
  let end = 0;
  for (const { 0: run, index } of text.matchAll(RUN)) {
    const between = text.slice(end, index);
    line += between.split('\n').length - 1;
    end = index + run.length;
    const parts = ends ? run.split(ends) : [run];
    for (const [i, part] of parts.entries()) {
      const joins = !code || i > 0 || /^[\s_-]*$/.test(between);
      words.push({ word: part.toLowerCase(), line, joins, part: parts.length > 1 });
    }
  }
  /** Whether a name starts at this word. @param {number} from */
  const starts = (from) => {
    let spaced = '';
    let joined = '';
    let joins = true;
    let split = false;
    for (let count = 1; count <= longest && from + count <= words.length; count++) {
      const next = words[from + count - 1];
      if (!next) break;
      spaced += count > 1 ? ` ${next.word}` : next.word;
      joined += next.word;
      if (count > 1) joins &&= next.joins;
      split ||= next.part;
      // Without a run that was split, it was looked at when each run was read whole.
      if (ends && !split) continue;
      if (code && split && joined.length < SHORTEST_SPLIT) continue;
      if (isName(spaced, joined, count, joins)) return true;
    }
    return false;
  };
  return words.filter((_, i) => starts(i)).map((word) => word.line);
}

/** Whether this runs for a pull request from a fork, which gets no secrets. */
function isFromFork() {
  const file = process.env.GITHUB_EVENT_PATH;
  if (!file || !existsSync(file)) return false;
  const { pull_request: request } = JSON.parse(readFileSync(file, 'utf8'));
  return Boolean(request) && request.head.repo?.full_name !== request.base.repo.full_name;
}

/**
 * @param {string} repo
 * @param {string[]} args
 * @returns {boolean} whether there is none
 */
export function checkNames(repo, args) {
  const onGitHub = Boolean(process.env.GITHUB_ACTIONS);
  const list = process.env.FORBIDDEN_TERMS ?? '';
  const file = join(repo, 'scripts/names.sha256');
  const names = readNames(list, existsSync(file) ? readFileSync(file, 'utf8') : '');
  if (!names) {
    if (list.trim()) throw new Error('FORBIDDEN_TERMS holds no name, so nothing can be checked.');
    if (existsSync(file)) {
      throw new Error('scripts/names.sha256 holds no name, so nothing can be checked.');
    }
    if (args.includes('--require-list') || (onGitHub && !isFromFork())) {
      throw new Error(
        'There is no list of names, so nothing can be checked. Set the secret FORBIDDEN_TERMS for this repository.',
      );
    }
    const note = 'There is no list of names (FORBIDDEN_TERMS), so names were not checked.';
    console.log(onGitHub ? `::warning title=Names::${note}` : note);
    return true;
  }
  /** @type {string[]} */
  const found = [];
  if (args.includes('--stdin')) {
    found.push(...findLines(readFileSync(0, 'utf8'), names).map((line) => `stdin:${line}`));
  } else {
    const tracked = execFileSync('git', ['ls-files', '-z'], { cwd: repo, encoding: 'utf8' });
    for (const [i, path] of tracked.split('\0').filter(Boolean).entries()) {
      // A path with a name in it is given by its place in `git ls-files`, so it is not printed.
      const hidden = findLines(path, names).length > 0;
      const shown = hidden ? `tracked file ${i + 1}` : path;
      if (hidden) found.push(`${shown}: its path`);
      if (LEFT.some((pattern) => pattern.test(path))) continue;
      let text = readFileSync(join(repo, path), 'utf8');
      if (text.includes('\0')) continue;
      // A license is quoted word for word, with the people it names.
      if (NOTICES.test(path)) text = text.replace(/^[ \t]*Copyright\b.*$/gim, '');
      found.push(...findLines(text, names).map((line) => `${shown}:${line}`));
    }
  }
  if (found.length === 0) {
    console.log('The list of names was read, and none of them is here.');
    return true;
  }
  if (onGitHub) {
    console.log(
      'A name that must stay out of this repo is in it. This log can be public, so it does not say where. ' +
        'Run the same check on your own machine, with the list in FORBIDDEN_TERMS.',
    );
  } else {
    for (const place of found) console.log(`${place} uses a name that must stay out of this repo`);
  }
  console.log(
    'Use generic words, such as "a brand kit" or "a sandboxed, ephemeral cloud dev environment".',
  );
  return false;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const repo = args.find((arg) => !arg.startsWith('--')) ?? '.';
  try {
    if (!checkNames(resolve(repo), args)) process.exitCode = 1;
  } catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
  }
}
