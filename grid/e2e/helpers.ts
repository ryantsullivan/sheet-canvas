import { AxeBuilder } from '@axe-core/playwright';
import type { Page } from '@playwright/test';
import type { MockSheet } from '../mock';
import type { GridController, GridHandle } from '../src';

declare global {
  interface Window {
    sheet: MockSheet;
    grid: GridController;
    handle: { current: GridHandle };
  }
}

export async function open(page: Page, query = 'sheet=plan'): Promise<void> {
  await page.goto(`/?${query}`);
  await page.getByRole('grid').waitFor();
  await page.evaluate(() => document.fonts.ready);
}

const parse = (address: string) => {
  const [, letters, row] = /^([A-Z]+)(\d+)$/.exec(address)!;
  return {
    row: Number(row),
    col: [...letters!].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0),
  };
};

/** Where a cell is on the page. */
export async function at(page: Page, address: string, x = 0.5, y = 0.5) {
  const { row, col } = parse(address);
  const box = await page.locator('.sg-grid').boundingBox();
  const r = await page.evaluate(
    ([row, col]) =>
      window.handle.current.rectOf({ top: row!, left: col!, bottom: row!, right: col! }),
    [row, col],
  );
  return { x: box!.x + r!.x + r!.width * x, y: box!.y + r!.y + r!.height * y };
}

export async function click(page: Page, address: string, options = {}): Promise<void> {
  const p = await at(page, address);
  await page.mouse.click(p.x, p.y, options);
}

export async function drag(page: Page, from: string, to: string): Promise<void> {
  const [a, b] = [await at(page, from), await at(page, to)];
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await page.mouse.move(b.x, b.y, { steps: 5 });
  await page.mouse.up();
}

export const input = (page: Page, address: string): Promise<string> =>
  page.evaluate(({ row, col }) => window.sheet.input(row, col), parse(address));

export const text = (page: Page, address: string): Promise<string | undefined> =>
  page.evaluate(({ row, col }) => window.sheet.cell(row, col)?.text, parse(address));

/** What axe finds wrong, once everything has faded in: half-faded text has too little contrast. */
export async function violations(page: Page) {
  await page.evaluate(() =>
    Promise.all(
      document
        .getAnimations()
        .filter((a) => a.effect?.getComputedTiming().endTime !== Infinity)
        .map((a) => a.finished.catch(() => null)),
    ),
  );
  return (await new AxeBuilder({ page }).analyze()).violations;
}
