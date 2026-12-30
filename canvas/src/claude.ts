import { AI, THE_AI } from '@canvas/design';
import { contains, isFilled, type GridController, type GridOverlay } from '@sheet-canvas/grid';
import type { ClaudeAtWork } from './workbook';

const FLAG = 16;

/**
 * Claude's place on a sheet: an outline in its color, and words for screen readers. The word AI goes above the
 * outline, or below it, where the cell is empty; it never hides a value.
 */
export function claudeOverlay(
  claude: ClaudeAtWork | null,
  id: string,
  grid: GridController,
): GridOverlay | null {
  if (!claude?.range || claude.sheet !== id) return null;
  const { range } = claude;
  const free = (row: number) => {
    if (row < 1 || row > grid.state.rows.count) return false;
    // Under a merged cell, what shows is what its first cell holds.
    const shown = grid.state.merges.first({ row, col: range.left });
    return !isFilled(grid.sheet.cell(shown.row, shown.col));
  };
  return {
    id: 'claude',
    draw(frame) {
      const { ctx } = frame;
      frame.outline(range, { color: 'var(--color-claude)', tint: 0.08 });
      const row = [range.top - 1, range.bottom + 1].find(free);
      if (row === undefined) return;
      ctx.font = "600 11px 'Inter Variable', system-ui, sans-serif";
      const width = Math.ceil(ctx.measureText(AI).width) + 10;
      frame.within({ ...range, top: row, bottom: row }, (r) => {
        const y = row < range.top ? r.y + r.height - FLAG : r.y;
        ctx.fillStyle = frame.color('var(--color-claude)');
        ctx.fillRect(r.x, y, width, FLAG);
        ctx.fillStyle = frame.color('var(--color-claude-text)');
        ctx.textAlign = 'left';
        ctx.textBaseline = 'middle';
        ctx.fillText(AI, r.x + 5, y + FLAG / 2 + 0.5);
      });
    },
    describe: (row, col) => (contains(range, row, col) ? `${THE_AI} is working here` : null),
  };
}
