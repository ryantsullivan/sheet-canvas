// What was done to the files on the page of all files, so that it can be undone and done again.
import { keyOf, type Back, type DeletedFile, type HomeFile } from './homeFiles';

/** A file, wherever it is by now. Every step that is about it has the same one. */
export interface Tracked {
  kind?: string;
  path: string;
  /** As the list had it last. */
  title: string;
  /** The line that it is behind. */
  aside?: string;
  gone?: boolean;
}

export interface Step {
  what: 'rename' | 'copy' | 'delete';
  file: Tracked;
  /** Of a renamed file: its title before, or none where the page did not know one, and the one it got. */
  before?: string;
  after?: string;
  /** The title it has since, as the list shows it: a canvas can keep one a little otherwise than typed. */
  kept?: string;
  /** Of a file that was deleted, or of a copy that was taken back. */
  id?: string;
  back?: Back;
  /** Once it is known whether it was done at all. */
  ready: Promise<unknown>;
  /** Its place among all that was asked for. */
  asked: number;
  /** It is being undone or done again. */
  claimed?: boolean;
}

export type Removed = { id?: string; back: Back };

/** What the page does for a step. Each fails with a sentence for the person. */
export interface Hands {
  rename: (file: Tracked, title: string) => Promise<void>;
  /** Left out where a file cannot be deleted. It answers nothing where the person wants to keep it. */
  remove?: (file: Tracked) => Promise<Removed | undefined>;
}

/** Why a step stays as it is, which is no failure. */
export type Kept = 'newer' | 'untitled' | 'copy' | 'wanted';

export interface Outcome {
  step: Step;
  /** The path from before, where the file came back to another one. */
  from: string;
  kept?: Kept;
}

export class Undoing {
  /** What can be undone and what can be done again, the next one at the end. */
  readonly done: Step[] = [];
  readonly undone: Step[] = [];
  private live = new Map<string, Tracked>();
  /** The files that went without this page. One can come back. */
  private lost = new Map<string, Tracked>();
  private listed = new Map<string, HomeFile>();
  /** Or nothing where the page does not say which files can be put back. */
  private deleted?: Set<string>;
  private coming = new Set<string>();
  /** One is undone after the other, in the order that the person asked. */
  private turn: Promise<unknown> = Promise.resolve();
  private asks = 0;

  constructor(
    private changed: () => void,
    public hands: Hands,
  ) {}

  /** The list as it is now. */
  sync(files: HomeFile[], deleted?: DeletedFile[]) {
    this.listed = new Map(files.map((f) => [keyOf(f), f]));
    this.deleted = deleted && new Set(deleted.map((d) => d.id));
    for (const [key, file] of this.live) {
      const now = this.listed.get(key);
      if (now) Object.assign(file, { title: now.title, aside: now.aside });
      else {
        this.live.delete(key);
        this.lost.set(key, file);
      }
    }
    for (const [key, file] of this.lost) {
      const now = this.listed.get(key);
      if (!now || this.live.has(key) || (file.title && file.title !== now.title)) continue;
      this.lost.delete(key);
      this.live.set(key, file);
    }
    this.keep();
  }

  /** Notes the titles that the list has for the files that were renamed. */
  private keep() {
    const seen = new Set<Tracked>();
    for (const step of this.done.toReversed()) {
      if (step.what !== 'rename' || seen.has(step.file)) continue;
      seen.add(step.file);
      const title = this.titleOf(step.file);
      if (!step.claimed && !step.kept && title !== step.before) step.kept = title;
    }
  }

  /** Its own title. While its canvas has not read the file, the list has only its name on disk. */
  private titleOf(file: Tracked) {
    const now = this.listed.get(keyOf(file));
    return now?.untitled ? undefined : now?.title;
  }

  private track(file: HomeFile): Tracked {
    const key = keyOf(file);
    const known = this.live.get(key);
    if (known) return known;
    const { kind, path, title, aside } = file;
    const it = { kind, path, title, aside };
    this.live.set(key, it);
    return it;
  }

  private goes(file: Tracked) {
    // It did not go without this page, and one that comes to its place is another.
    for (const at of [this.live, this.lost])
      if (at.get(keyOf(file)) === file) at.delete(keyOf(file));
    file.gone = true;
  }

  private returns(file: Tracked, path: string) {
    if (this.lost.get(keyOf(file)) === file) this.lost.delete(keyOf(file));
    file.path = path;
    file.gone = false;
    this.live.set(keyOf(file), file);
  }

  /** It has its place among the others from the moment that it is asked for. */
  private async add<T>(
    step: Omit<Step, 'ready' | 'asked'>,
    work: Promise<T>,
    then: (step: Step, got: T) => void,
  ) {
    const it: Step = { ...step, ready: Promise.resolve(), asked: ++this.asks };
    this.done.push(it);
    it.ready = work.then(
      (got) => {
        then(it, got);
        // After something new, what was undone before is not done again.
        this.undone.length = 0;
        this.keep();
      },
      () => drop(this.done, it),
    );
    this.changed();
    await it.ready;
    this.changed();
    return work;
  }

  rename(file: HomeFile, after: string, work: Promise<void>) {
    const step = {
      what: 'rename' as const,
      file: this.track(file),
      before: file.untitled ? undefined : file.title,
      after,
    };
    return this.add(step, work, () => {});
  }

  copy(file: HomeFile, work: Promise<string>) {
    const copy: Tracked = { kind: file.kind, path: '', title: '' };
    return this.add({ what: 'copy', file: copy }, work, (_, path) => this.returns(copy, path));
  }

  remove(file: HomeFile, work: Promise<Removed>) {
    const it = this.track(file);
    return this.add({ what: 'delete', file: it }, work, (step, how) => {
      Object.assign(step, how);
      this.goes(it);
    });
  }

  /** What Undo or Redo is about now. */
  next(all: Step[]) {
    return all.findLast((s) => !s.claimed);
  }

  /** Undo the last step, or this one. It answers nothing where there is nothing to undo. */
  undo(step = this.next(this.done)) {
    return this.go(step, this.done, this.undone);
  }

  redo() {
    return this.go(this.next(this.undone), this.undone, this.done);
  }

  private async go(step: Step | undefined, from: Step[], to: Step[]): Promise<Outcome | undefined> {
    if (!step || step.claimed || !from.includes(step) || this.comes(step)) return;
    step.claimed = true;
    this.changed();
    const { asks } = this;
    // Something new can still be under way, and then there is nothing to do again.
    const first = from === this.done ? from.filter((s) => s.file === step.file) : this.done;
    const run = Promise.all([this.turn, step.ready, ...first.map((s) => s.ready)]).then(
      async () => {
        // It was not done in the end, or its file was put back from the list.
        if (!from.includes(step) || this.comes(step)) {
          step.claimed = false;
          return;
        }
        const before = step.file.path;
        let kept: Kept | undefined;
        try {
          kept = await (step.what === 'rename'
            ? this.title(step, from === this.done)
            : (step.what === 'delete') === (from === this.done)
              ? this.restore(step)
              : this.erase(step));
        } catch (why) {
          this.later(step, from);
          throw why;
        } finally {
          step.claimed = false;
        }
        drop(from, step);
        if (!kept && to === this.done) {
          // Before what was asked for since.
          const after = to.findIndex((s) => s.asked > asks);
          to.splice(after < 0 ? to.length : after, 0, step);
        } else if (!kept && !this.done.some((s) => s.asked > asks)) to.push(step);
        this.keep();
        return { step, from: before, kept };
      },
    );
    this.turn = run.catch(() => {});
    try {
      return await run;
    } finally {
      this.changed();
    }
  }

  /**
   * One that failed has its turn again after all others, in case it can never be undone. What was done to
   * its file before it goes along, since that can only be undone after it.
   */
  private later(step: Step, from: Step[]) {
    if (!from.includes(step)) return;
    const { file, id } = step;
    if (file.gone && id && this.deleted?.has(id) === false && this.listed.has(keyOf(file))) {
      // Another tab brought it back.
      drop(from, step);
      this.returns(file, file.path);
      return;
    }
    const its = from.filter((s, i) => s.file === file && i <= from.indexOf(step));
    for (const one of its) drop(from, one);
    from.unshift(...its);
  }

  private async title(step: Step, undoes: boolean): Promise<Kept | undefined> {
    const { file, kept } = step;
    const now = this.titleOf(file);
    // Claude or another tab renamed it since.
    if (kept && now && plain(now) !== plain(kept)) return 'newer';
    const title = undoes ? step.before : step.after;
    if (!title) return 'untitled';
    await this.hands.rename(file, title);
    const key = keyOf(file);
    const listed = this.listed.get(key);
    // The list is given a little later, and until then the title in it is out of date.
    this.listed.delete(key);
    if (undoes) {
      // As the list had it, so this is what the renaming before it gave.
      step.kept = title;
      const before = this.done.findLast(
        (s) => s !== step && s.what === 'rename' && s.file === file,
      );
      if (before) before.kept = title;
      if (listed) this.listed.set(key, { ...listed, title, untitled: undefined });
    } else step.kept = undefined;
    return undefined;
  }

  /** Its file is being put back from the list of the deleted ones. */
  private comes(step: Step) {
    return !!step.id && this.coming.has(step.id);
  }

  private async restore(step: Step) {
    if (step.id) this.coming.add(step.id);
    try {
      this.returns(step.file, (await step.back!()) || step.file.path);
    } finally {
      if (step.id) this.coming.delete(step.id);
    }
    return undefined;
  }

  private async erase(step: Step): Promise<Kept | undefined> {
    if (!this.hands.remove) return 'copy';
    const how = await this.hands.remove(step.file);
    if (!how) return 'wanted';
    step.id = undefined;
    Object.assign(step, how);
    this.goes(step.file);
    return undefined;
  }

  /** A file is put back from the list of the deleted ones. It answers nothing where that is under way. */
  async putBack(file: DeletedFile, work: () => Promise<string>): Promise<string | undefined> {
    if (this.coming.has(file.id)) return;
    this.coming.add(file.id);
    try {
      const path = await work();
      // Undo has nothing more to do for it.
      const step = [...this.done, ...this.undone].find((s) => s.id === file.id);
      if (step) {
        drop(this.done, step);
        drop(this.undone, step);
      }
      const lost = this.lost.get(keyOf(file));
      const it = step?.file ?? (lost?.title === file.title ? lost : undefined);
      if (it) {
        this.returns(it, path);
      }
      this.changed();
      return path;
    } finally {
      this.coming.delete(file.id);
    }
  }
}

/** A title as the engine keeps it, however it was typed (`plain_title` in the engine's `files.rs`). */
function plain(title: string) {
  return [...title.trim().split(/\s+/).join(' ')].slice(0, 200).join('').trimEnd();
}

function drop(all: Step[], step: Step) {
  const at = all.indexOf(step);
  if (at >= 0) all.splice(at, 1);
}
