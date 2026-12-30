// The words that were picked as a press began. On some systems a right-click picks the word under it
// first, which is not what the person picked.
let before: { text: string; ranges: Range[] } = { text: '', ranges: [] };

const keep = () => {
  const now = getSelection();
  const ranges = now ? Array.from({ length: now.rangeCount }, (_, i) => now.getRangeAt(i)) : [];
  before = { text: String(now ?? ''), ranges: ranges.map((r) => r.cloneRange()) };
};

if (typeof document !== 'undefined') {
  document.addEventListener('pointerdown', keep, true);
  document.addEventListener('keydown', keep, true);
}

/** The words picked in an element, as its menu opens. */
export function pickedIn(element: Element): string {
  return before.text && before.ranges.some((r) => r.intersectsNode(element)) ? before.text : '';
}

/** Whether a point is on the words that were picked. */
export const pickedAt = (x: number, y: number): boolean =>
  before.text !== '' &&
  before.ranges.some((r) =>
    [...r.getClientRects()].some(
      (box) => x >= box.left && x <= box.right && y >= box.top && y <= box.bottom,
    ),
  );
