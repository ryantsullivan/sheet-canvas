import { expect, test } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';

const drawing = (words: string) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="560" height="200" viewBox="0 0 560 200" onload="window.ran = 1"><title>Costs</title><script>window.ran = 2</script><image href="https://a.example/x.png" onerror="window.ran = 3" width="9" height="9"/><rect id="a" width="560" height="200" fill="#eef"/><text x="20" y="60">${words}</text></svg>`;

test('a block is drawn again when its file changes, and leads to the file', async ({ page }) => {
  const asked: URL[] = [];
  const away: string[] = [];
  let words = 'Rent 1,200';
  let back = false;
  let change = () => {};
  await page.routeWebSocket(/\/ws\?/, (socket) => {
    expect(new URL(socket.url()).searchParams.get('doc')).toBe('sheet:unit-costs.sheet');
    change = () => socket.send(Buffer.from([0, 2, 0]));
  });
  page.on('request', (r) => r.url().includes('a.example') && away.push(r.url()));
  await page.route('**/api/embed?*', (route) => {
    const url = new URL(route.request().url());
    asked.push(url);
    if (url.searchParams.get('kind') === 'deck' && !back) {
      return route.fulfill({
        json: {
          svg: drawing('No'),
          title: 'gone.deck',
          live: [],
          problem: 'There is no such deck',
        },
      });
    }
    return route.fulfill({
      json: {
        svg: drawing(words),
        title: 'Costs by month',
        live: url.searchParams.get('kind') === 'sheet' ? ['sheet:unit-costs.sheet'] : [],
        href: '/k/sheet/?book=unit-costs.sheet&at=Costs!A1%3AB3',
      },
    });
  });
  await page.goto('/block.html');
  const block = page.getByRole('img', { name: 'Costs by month' });
  await expect(block).toContainText('Rent 1,200');
  await expect(
    page.getByRole('link', { name: 'Open the workbook unit-costs.sheet' }),
  ).toHaveAttribute('href', '/k/sheet/?book=unit-costs.sheet&at=Costs!A1%3AB3');
  expect(Object.fromEntries(asked[0]!.searchParams)).toMatchObject({ w: '560', h: '200' });

  words = 'Rent 1,300';
  change();
  await expect(block).toContainText('Rent 1,300');
  await page.getByRole('button', { name: 'Show more rows' }).click();
  await expect.poll(() => asked.at(-1)!.searchParams.get('view')).toBe('Costs!A1:B9');

  // Nothing in a drawing runs or fetches.
  expect(await page.evaluate(() => (window as unknown as { ran?: number }).ran)).toBeUndefined();
  expect(away).toEqual([]);

  const gone = page.getByRole('status');
  await expect(gone).toContainText('There is no such deck.');
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  back = true;
  await gone.getByRole('button', { name: 'Try again' }).click();
  await expect(page.getByRole('img', { name: 'Costs by month' })).toHaveCount(2);
});

test('a block keeps its pictures and fonts, and fetches nothing', async ({ page }) => {
  const away: string[] = [];
  page.on('request', (r) => r.url().includes('a.example') && away.push(r.url()));
  await page.routeWebSocket(/\/ws\?/, () => {});
  const logo = 'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciLz4=';
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 90 90"><style>@font-face{font-family:"Brand";src:url(data:font/woff2;base64,AAAA)}</style><style>.a{fill:u\\72l(https://a.example/p.svg#a)}</style><image href="${logo}" width="9" height="9"/><rect class="a" style="fill:u\\72 l(https://a.example/q.svg#a)" width="9" height="9"/><use href="${logo}#x"/></svg>`;
  await page.route('**/api/embed?*', (route) =>
    route.fulfill({ json: { svg, title: 'Logo', live: [] } }),
  );
  await page.goto('/block.html');
  const block = page.getByRole('img', { name: 'Logo' }).first();
  await expect(block.locator('image')).toHaveAttribute('href', logo);
  await expect(block.locator('use')).not.toHaveAttribute('href');
  await expect(block.locator('rect')).not.toHaveAttribute('style');
  await expect(block.locator('style')).toHaveCount(1);
  expect(
    await page.evaluate(() => [...document.fonts].filter((f) => /Brand/.test(f.family)).length),
  ).toBe(1);
  expect(away).toEqual([]);
});

test('a block says that its file is gone once it no longer hears of it', async ({ page }) => {
  let gone = false;
  let close = () => {};
  await page.routeWebSocket(/\/ws\?/, (socket) => {
    close = () => void socket.close();
  });
  await page.route('**/api/embed?*', (route) =>
    route.fulfill({
      json: gone
        ? { svg: drawing('No'), title: 'a', live: [], problem: 'It is not there any more' }
        : { svg: drawing('Rent'), title: 'Costs', live: ['sheet:a.sheet'] },
    }),
  );
  await page.goto('/block.html');
  await expect(page.getByRole('img', { name: 'Costs' }).first()).toBeVisible();
  await page.waitForTimeout(300);
  gone = true;
  close();
  await expect(page.getByText('It is not there any more.').first()).toBeVisible();
});
