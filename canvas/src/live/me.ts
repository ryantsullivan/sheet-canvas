// The person at this page. The workbook's files are shared, so a comment is saved with the name that
// the person's commits have, and only this browser shows it as "You".

const MINE = 'sheet-canvas:comments';
const KEPT = 500;

function ids(): string[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(MINE) ?? '[]');
    return Array.isArray(saved) ? saved.filter((id) => typeof id === 'string') : [];
  } catch {
    // Without storage, the page knows them while it is open.
    return [];
  }
}

/** The comments that were written in this browser. */
export class Mine {
  private readonly known = new Set(ids());

  has = (id: string): boolean => this.known.has(id);

  add(id: string): void {
    this.known.add(id);
    try {
      const all = [...new Set([...ids(), id])];
      localStorage.setItem(MINE, JSON.stringify(all.slice(-KEPT)));
    } catch {
      // As above.
    }
  }
}
