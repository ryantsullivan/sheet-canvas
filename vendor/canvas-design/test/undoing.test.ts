import { beforeEach, describe, expect, it } from 'vitest';
import { keyOf, type DeletedFile, type HomeFile } from '../src/patterns/homeFiles';
import { Undoing, type Removed } from '../src/patterns/undoing';

/** A project whose actions take as long as the test says, and fail when it says so. */
class Project {
  files: HomeFile[] = [];
  deleted: (DeletedFile & { file: HomeFile })[] = [];
  asked: string[] = [];
  refuses = false;
  private n = 0;
  steps: Undoing = new Undoing(() => {}, {
    rename: (file, title) => this.rename(file.path, title),
    remove: (file) => this.remove(file.path),
  });

  constructor(...paths: string[]) {
    this.files = paths.map((path) => ({ kind: 'deck', path, title: `First ${path}`, about: '' }));
    this.sync();
  }
  sync = () => this.steps.sync(this.files, this.deleted);
  at = (path: string) => this.files.find((f) => f.path === path)!;
  title = (path: string) => this.at(path)?.title;
  private async answer(what: string) {
    this.asked.push(what);
    await new Promise((done) => setTimeout(done, 5));
    if (this.refuses) throw new Error(`It was not done: ${what}`);
  }
  async rename(path: string, title: string) {
    await this.answer(`rename ${path} ${title}`);
    this.files = this.files.map((f) =>
      f.path === path ? { ...f, title, untitled: undefined } : f,
    );
    this.sync();
  }
  async remove(path: string): Promise<Removed> {
    await this.answer(`delete ${path}`);
    const [file, id] = [this.at(path), String(this.n++)];
    this.files = this.files.filter((f) => f !== file);
    this.deleted = [...this.deleted, { id, path, kind: 'deck', title: file.title, when: '', file }];
    this.sync();
    return { id, back: () => this.restore(id) };
  }
  async restore(id: string) {
    await this.answer(`restore ${id}`);
    const it = this.deleted.find((d) => d.id === id);
    if (!it) throw new Error('It is not among the deleted files any more.');
    this.deleted = this.deleted.filter((d) => d !== it);
    const path = this.at(it.path) ? `${it.path}-2` : it.path;
    this.files = [...this.files, { ...it.file, path }];
    this.sync();
    return path;
  }
  async copy(path: string) {
    await this.answer(`copy ${path}`);
    this.files = [...this.files, { ...this.at(path), path: `copy-${path}`, title: 'Copy' }];
    this.sync();
    return `copy-${path}`;
  }
  // As the person does them.
  names = (path: string, title: string) =>
    this.steps.rename(this.at(path), title, this.rename(path, title));
  deletes = (path: string) => this.steps.remove(this.at(path), this.remove(path));
  copies = (path: string) => this.steps.copy(this.at(path), this.copy(path));
  /** Another file takes a path. */
  other(path: string, title: string) {
    this.files = [...this.files, { kind: 'deck', path, title, about: '' }];
    this.sync();
  }
}

let p: Project;
beforeEach(() => {
  p = new Project('a', 'b');
});

describe('undo on the page of all files', () => {
  it('takes titles back in turn, and gives them again', async () => {
    await p.names('a', 'One');
    await p.names('a', 'Two');
    await Promise.all([p.steps.undo(), p.steps.undo()]);
    expect(p.title('a')).toBe('First a');
    await Promise.all([p.steps.redo(), p.steps.redo()]);
    expect(p.title('a')).toBe('Two');
    await p.steps.undo();
    expect(p.title('a')).toBe('One');
    // After something new there is nothing to do again.
    await p.names('b', 'Other');
    expect(await p.steps.redo()).toBeUndefined();
  });

  it('waits for what was asked just before', async () => {
    await p.deletes('b');
    const naming = p.names('a', 'One');
    const undone = p.steps.undo();
    await naming;
    expect((await undone)!.step.what).toBe('rename');
    expect(p.title('a')).toBe('First a');
    expect(p.at('b')).toBeUndefined();
  });

  it('undoes nothing else where that was refused', async () => {
    await p.deletes('b');
    p.refuses = true;
    const naming = p.names('a', 'One').catch((e: Error) => e.message);
    const undone = p.steps.undo();
    expect(await naming).toContain('It was not done');
    expect(await undone).toBeUndefined();
    expect(p.at('b')).toBeUndefined();
    expect(p.steps.next(p.steps.done)!.what).toBe('delete');
  });

  it('keeps the order of titles where one could not be taken back', async () => {
    await p.names('a', 'One');
    await p.names('a', 'Two');
    p.refuses = true;
    await expect(p.steps.undo()).rejects.toThrow('It was not done');
    p.refuses = false;
    await p.steps.undo();
    expect(p.title('a')).toBe('One');
    await p.steps.undo();
    expect(p.title('a')).toBe('First a');
  });

  it('leaves a title that was given since, but not one that is only not read yet', async () => {
    await p.names('a', 'One');
    p.files = p.files.map((f) => (f.path === 'a' ? { ...f, title: 'a', untitled: true } : f));
    p.sync();
    await p.steps.undo();
    expect(p.title('a')).toBe('First a');
    await p.names('a', 'Two');
    p.files = p.files.map((f) => (f.path === 'a' ? { ...f, title: 'By another' } : f));
    p.sync();
    expect((await p.steps.undo())!.kept).toBe('newer');
    expect(p.title('a')).toBe('By another');
  });

  it('knows a title that the engine keeps without the extra spaces', async () => {
    const keeps = (typed: string) => p.rename('a', typed.trim().replace(/\s+/g, ' '));
    p.steps.hands.rename = (_, title) => keeps(title);
    await p.steps.rename(p.at('a'), 'Sales   plan', keeps('Sales   plan'));
    // The page can still show the title as it was typed.
    await p.steps.rename({ ...p.at('a'), title: 'Sales   plan' }, 'Two', keeps('Two'));
    expect((await p.steps.undo())!.kept).toBeUndefined();
    p.sync();
    expect((await p.steps.redo())!.kept).toBeUndefined();
    expect(p.title('a')).toBe('Two');
    await p.steps.undo();
    p.sync();
    expect((await p.steps.undo())!.kept).toBeUndefined();
    expect(p.title('a')).toBe('First a');
  });

  it('gives no file its name on disk as a title', async () => {
    p.files = p.files.map((f) => ({ ...f, untitled: true }));
    p.sync();
    await p.names('a', 'One');
    expect((await p.steps.undo())!.kept).toBe('untitled');
    expect(p.title('a')).toBe('One');
  });

  it('follows a file to another place, and leaves the one that took its own', async () => {
    await p.names('a', 'One');
    await p.names('a', 'Two');
    await p.deletes('a');
    p.other('a', 'New');
    await p.names('a', 'Newer');
    await p.steps.undo();
    await p.steps.undo();
    expect([p.title('a'), p.title('a-2')]).toEqual(['New', 'Two']);
    await p.steps.undo();
    await p.steps.undo();
    expect([p.title('a'), p.title('a-2')]).toEqual(['New', 'First a']);
  });

  it('follows one that another tab deleted and this one put back', async () => {
    await p.names('a', 'One');
    await p.names('a', 'Two');
    await p.remove('a');
    p.other('a', 'New');
    await p.steps.putBack(p.deleted[0]!, () => p.restore('0'));
    await p.steps.undo();
    await p.steps.undo();
    expect([p.title('a'), p.title('a-2')]).toEqual(['New', 'First a']);
  });

  it('goes on where another tab brought the file back', async () => {
    await p.names('a', 'One');
    await p.deletes('a');
    await p.restore('0');
    await expect(p.steps.undo()).rejects.toThrow('not among the deleted');
    await p.steps.undo();
    expect(p.title('a')).toBe('First a');
  });

  it('keeps a copy that the person wants to keep, and has nothing more to undo', async () => {
    const { steps } = p;
    await p.copies('a');
    steps.hands = { ...steps.hands, remove: () => Promise.resolve(undefined) };
    expect((await steps.undo())!.kept).toBe('wanted');
    expect(p.at('copy-a')).toBeDefined();
    expect([steps.next(steps.done), steps.next(steps.undone)]).toEqual([undefined, undefined]);
  });

  it('takes a copy back, and brings it again', async () => {
    await p.deletes('b');
    await p.copies('a');
    await p.names('copy-a', 'Mine');
    await p.steps.undo();
    await p.steps.undo();
    expect(p.files.map(keyOf)).toEqual(['deck:a']);
    await p.steps.redo();
    await p.steps.redo();
    expect(p.title('copy-a')).toBe('Mine');
    await p.steps.undo();
    await p.steps.undo();
    await p.steps.undo();
    expect(p.files.map(keyOf)).toEqual(['deck:a', 'deck:b']);
    // A deletion is done again too.
    await p.steps.redo();
    expect(p.files.map(keyOf)).toEqual(['deck:a']);
    await p.steps.undo();
    expect(p.at('b')).toBeDefined();
  });

  it('undoes one deletion of several, once', async () => {
    await p.deletes('a');
    await p.deletes('b');
    const first = p.steps.done[0]!;
    await Promise.all([p.steps.undo(first), p.steps.undo(first)]);
    expect(p.files.map(keyOf)).toEqual(['deck:a']);
    expect(p.asked.filter((a) => a.startsWith('restore'))).toHaveLength(1);
  });

  it('has a redo in its place, whatever was done meanwhile', async () => {
    await p.deletes('b');
    await p.steps.undo();
    const again = p.steps.redo();
    await p.names('a', 'One');
    await again;
    expect(p.steps.done.map((s) => s.what)).toEqual(['delete', 'rename']);
  });

  it('can still redo after something was refused', async () => {
    await p.names('a', 'One');
    await p.steps.undo();
    p.refuses = true;
    await expect(p.deletes('b')).rejects.toThrow();
    p.refuses = false;
    await p.steps.redo();
    expect(p.title('a')).toBe('One');
  });

  it('takes a new file for another one, also with the same title', async () => {
    await p.deletes('a');
    p.other('a', 'First a');
    await p.names('a', 'Draft');
    await p.steps.undo(p.steps.done[0]);
    await p.steps.undo();
    expect([p.title('a'), p.title('a-2')]).toEqual(['First a', 'First a']);
    expect(p.asked.at(-1)).toBe('rename a First a');
  });

  it('leaves alone what is being put back', async () => {
    await p.deletes('a');
    const back = p.steps.putBack(p.deleted[0]!, () => p.restore('0'));
    expect(await p.steps.undo()).toBeUndefined();
    await back;
    expect(p.asked.filter((a) => a.startsWith('restore'))).toHaveLength(1);
  });

  it('keeps a deletion that failed to come back where the page has no list of them', async () => {
    p.sync = () => p.steps.sync(p.files);
    await p.deletes('a');
    p.other('a', 'New');
    p.refuses = true;
    await expect(p.steps.undo()).rejects.toThrow();
    p.refuses = false;
    await p.steps.undo();
    expect(p.title('a-2')).toBe('First a');
  });

  it('gives again what was undone while it was still under way', async () => {
    const naming = p.names('a', 'One');
    const undone = p.steps.undo();
    await naming;
    await undone;
    await p.steps.redo();
    expect(p.title('a')).toBe('One');
  });

  it('gives nothing again over something new that is under way', async () => {
    await p.names('a', 'One');
    await p.steps.undo();
    const naming = p.names('a', 'Two');
    expect(await p.steps.redo()).toBeUndefined();
    await naming;
    expect(p.title('a')).toBe('Two');
  });
});
