// @ts-check
/**
 * Finds names that must never appear in a canvas's repository. The list comes from the variable
 * FORBIDDEN_TERMS, one name per line, which CI fills from a secret, or from `scripts/names.sha256`, a file with
 * the SHA-256 of each name's words in lower case, with a space between them and eight words at most. Neither is printed: a finding gives only its place.
 *
 *   node scripts/plugin.mjs names                                 every tracked file, its path too
 *   git log --format=%B | node scripts/plugin.mjs names --stdin   commit messages, or a pull request's text
 *
 * Either one ends without a pass when `scripts/names.sha256` is there and holds no name, and with
 * `--require-list` also when there is no list at all.
 *
 * Words are runs of letters and digits, so `a-b`, `a_b` and `A B` are the same two words. A run is read three
 * ways: whole, split where a capital follows a small letter or a digit (`aB`), and split at every change between
 * capitals, small letters and digits (`ABCar`, `ab2`). A name is found as whole words, however they are joined.
 */
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

/** Vendored code is checked in its own repository. */
const LEFT = [
  /^vendor\//,
  /(^|\/)(Cargo\.lock|pnpm-lock\.yaml|names\.sha256)$/,
  /\.(png|jpe?g|gif|webp|ico|woff2?|ttf|otf|pptx|xlsx|parquet|wasm|mp4)$/,
];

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
 * Whether these words, one after the other, are a name. `joins` says whether they may also be one word that
 * was split.
 * @typedef {(words: string[], joins: boolean) => boolean} IsName
 */

/** @type {Map<string, string>} */
const hashes = new Map();
/** @param {string} text */
function sha(text) {
  let hash = hashes.get(text);
  if (!hash) hashes.set(text, (hash = createHash('sha256').update(text).digest('hex')));
  return hash;
}

/**
 * Reads a list of names and one of hashes, each with a line for each name. A line of the second that begins with
 * `#` is a note. There is nothing to check when both are empty.
 * @param {string} list
 * @param {string} [hashList]
 * @returns {{ isName: IsName, longest: number } | undefined}
 */
export function readNames(list, hashList = '') {
  /** @type {Map<string, number>} */
  const names = new Map();
  const hashed = new Set();
  for (const line of list.split('\n')) {
    if (wordsOf(line).length) names.set(wordsOf(line).join(''), wordsOf(line).length);
  }
  for (const [i, line] of hashList.split('\n').entries()) {
    const hash = line.trim().toLowerCase();
    if (!hash || hash.startsWith('#')) continue;
    if (!/^[0-9a-f]{64}$/.test(hash)) {
      throw new Error(`Line ${i + 1} of the hashed names is not a SHA-256 in hexadecimal digits.`);
    }
    hashed.add(hash);
  }
  if (!names.size && !hashed.size) return undefined;
  /** @type {IsName} */
  const isName = (words, joins) => {
    const joined = words.join('');
    const whole = names.get(joined) === words.length || hashed.has(sha(words.join(' ')));
    const may = words.length === 1 || (joins && joined.length >= SHORTEST_SPLIT);
    return whole || (may && (names.has(joined) || hashed.has(sha(joined))));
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
  return words
    .filter((_, i) => {
      const next = words.slice(i, i + longest);
      return next.some((_, n) => {
        const these = next.slice(0, n + 1);
        // Without a run that was split, it was looked at when each run was read whole.
        if (ends && !these.some(({ part }) => part)) return false;
        const spelled = these.map(({ word }) => word);
        if (code && these.some(({ part }) => part) && spelled.join('').length < SHORTEST_SPLIT) {
          return false;
        }
        return isName(
          spelled,
          these.slice(1).every(({ joins }) => joins),
        );
      });
    })
    .map(({ line }) => line);
}

/**
 * @param {string} repo
 * @param {string[]} args
 * @returns {boolean} whether there is none
 */
export function checkNames(repo, args) {
  const file = join(repo, 'scripts/names.sha256');
  const kept = existsSync(file) ? readFileSync(file, 'utf8') : '';
  const names = readNames(process.env.FORBIDDEN_TERMS ?? '', kept);
  if (!names) {
    if (existsSync(file)) {
      throw new Error('scripts/names.sha256 holds no name, so nothing can be checked.');
    }
    if (args.includes('--require-list')) {
      throw new Error('There is no list of names (FORBIDDEN_TERMS or scripts/names.sha256).');
    }
    const note = 'There is no list of names (FORBIDDEN_TERMS), so names were not checked.';
    console.log(process.env.GITHUB_ACTIONS ? `::warning title=Names::${note}` : note);
    return true;
  }
  /** @type {string[]} */
  const found = [];
  if (args.includes('--stdin')) {
    found.push(...findLines(readFileSync(0, 'utf8'), names).map((line) => `stdin:${line}`));
  } else {
    const list = execFileSync('git', ['ls-files', '-z'], { cwd: repo, encoding: 'utf8' });
    for (const [i, path] of list.split('\0').filter(Boolean).entries()) {
      // A path with a name in it is given by its place in `git ls-files`, so it is not printed.
      const hidden = findLines(path, names).length > 0;
      const shown = hidden ? `tracked file ${i + 1}` : path;
      if (hidden) found.push(`${shown}: its path`);
      if (LEFT.some((pattern) => pattern.test(path))) continue;
      const text = readFileSync(join(repo, path), 'utf8');
      if (text.includes('\0')) continue;
      found.push(...findLines(text, names).map((line) => `${shown}:${line}`));
    }
  }
  for (const place of found) console.log(`${place} uses a name that must stay out of this repo`);
  if (found.length > 0) {
    console.log(
      'Use generic words, such as "a brand kit" or "a sandboxed, ephemeral cloud dev environment".',
    );
  }
  return found.length === 0;
}
