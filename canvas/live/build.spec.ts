import { expect, test, type Page } from '@playwright/test';
import { Engine } from './engine';

// Claude's calls when someone asks for a dashboard on a file of bike rides, in the order that
// skills/dashboard gives them, with the page open all the while.

const BOOK = 'rides.sheet';
const CHOICE = 'Rides[Station],$C$1';
const PERIOD = 'Rides[Day],">="&$C$2,Rides[Day],"<"&$C$3';

interface Built {
  version: string;
  canvas: string;
  tiles: { id: string; shows?: string; problem?: string }[];
  findings: { rule: string }[];
}

const tile = (page: Page, name: string) => page.getByRole('region', { name, exact: true });
const figure = (page: Page, name: string) => tile(page, name).locator('.sd-value');

test('a dashboard takes shape on the page while AI builds it', async ({ page }) => {
  const engine = await Engine.start('examples/data', 'data');
  let version: string | undefined;
  const call = async (name: string, args: object) => {
    const out = await engine.tool<Built>(name, {
      path: BOOK,
      ...(version && { version }),
      ...args,
    });
    version = out.version;
    return out;
  };

  const { canvas } = await call('new_workbook', {
    name: 'Bike rides',
    sheets: ['Dashboard', 'Rides'],
  });
  await page.goto(canvas);
  await call('link_data', { file: 'data/bike-rides.csv', name: 'Rides', at: 'Rides!A1' });

  // The layout comes first, and each tile says what it waits for.
  const layout = await call('add_dashboard', {
    sheet: 'Dashboard',
    subtitle: 'Rides on twelve days, at four stations',
    takeaway: { ref: 'B9' },
    filters: [
      { cell: 'B1', control: 'choice', label: 'Station', columns: ['Rides[Station]'] },
      { cell: 'B2', to: 'B3', control: 'dates', label: 'Period', columns: ['Rides[Day]'] },
    ],
    tiles: [
      { id: 'rides', type: 'kpi', title: 'Rides', value: 'B6', trend: 'D13:D24' },
      { id: 'members', type: 'kpi', title: 'Share of members', value: 'B8' },
      { id: 'by-day', type: 'chart', chart: 'rides-by-day', width: 7 },
      { id: 'by-station', type: 'chart', chart: 'rides-by-station', width: 5 },
      { id: 'rows', type: 'table', title: 'Every count', source: 'Rides', width: 12, rows: 8 },
    ],
  });
  expect(layout.tiles.filter((t) => t.problem).map((t) => t.id)).toEqual([
    'rides',
    'members',
    'by-day',
    'by-station',
  ]);
  await expect(tile(page, 'Rides')).toContainText('Its cell is empty.');
  await expect(page.getByText('There is no chart here.')).toHaveCount(2);
  await expect(tile(page, 'Every count').getByRole('row')).toHaveCount(9);
  await expect(page.locator('.sd-takeaway')).toHaveCount(0);

  // Then the figures.
  const days = ['01', '02', '03', '04', '05', '06'].flatMap((m) => [
    `2026-${m}-05`,
    `2026-${m}-19`,
  ]);
  const stations = ['Harbour Square', 'Mill Lane', 'North Gate', 'University'];
  await call('write_range', {
    blocks: [
      {
        at: 'Dashboard!A1',
        values: [
          ['Station', null, '=IF(B1="All","<>All",B1)'],
          ['From', null, '=IF(B2="",0,B2)'],
          ['To', null, '=IF(B3="",DATE(9999,12,31),B3+1)'],
        ],
      },
      { at: 'Dashboard!A5:B5', role: 'header', values: ['Figure', 'Value'] },
      {
        at: 'Dashboard!A6',
        values: [
          ['Rides', `=SUMIFS(Rides[Rides],${CHOICE},${PERIOD})`],
          ['Rides by members', `=SUMIFS(Rides[Rides],${CHOICE},${PERIOD},Rides[Rider],"Member")`],
          ['Share of members', '=IF(B6=0,NA(),B7/B6)'],
          ['Takeaway', '="Members make "&TEXT(B8,"0%")&" of "&TEXT(B6,"#,##0")&" rides."'],
        ],
      },
      { at: 'Dashboard!A12:D12', role: 'header', values: ['Day', 'Member', 'Casual', 'All'] },
      { at: 'Dashboard!A13', format: 'date', values: days.map((day) => [day]) },
      {
        at: 'Dashboard!B13:C24',
        values: `=SUMIFS(Rides[Rides],${CHOICE},Rides[Day],$A13,${PERIOD},Rides[Rider],B$12)`,
      },
      { at: 'Dashboard!D13:D24', values: '=B13+C13' },
      { at: 'Dashboard!A26:B26', role: 'header', values: ['Station', 'Rides'] },
      { at: 'Dashboard!A27', values: stations.map((name) => [name]) },
      {
        at: 'Dashboard!B27:B30',
        values: `=SUMIFS(Rides[Rides],Rides[Station],$A27,${CHOICE},${PERIOD})`,
      },
    ],
  });
  await call('set_style', {
    cells: [
      { range: 'Dashboard!B6:B7', format: 'integer' },
      { range: 'Dashboard!B8', format: 'percent0' },
    ],
  });
  await expect(figure(page, 'Rides')).toHaveText('17,692');
  await expect(figure(page, 'Share of members')).toHaveText('70%');
  await expect(page.locator('.sd-takeaway')).toContainText('Members make 70% of 17,692 rides.');
  await expect(page.getByText('There is no chart here.')).toHaveCount(2);

  // Then one chart after the other.
  await call('add_chart', {
    id: 'rides-by-day',
    type: 'line',
    title: 'Casual rides grow into summer',
    subtitle: 'Rides on each day counted',
    categories: 'Dashboard!A13:A24',
    series: ['B', 'C'].map((col) => ({
      name: { ref: `Dashboard!${col}12` },
      values: `Dashboard!${col}13:${col}24`,
    })),
  });
  await expect(tile(page, 'Casual rides grow into summer').locator('svg').first()).toBeVisible();
  await expect(page.getByText('There is no chart here.')).toHaveCount(1);
  await call('add_chart', {
    id: 'rides-by-station',
    type: 'bar',
    title: 'Harbour Square leads',
    subtitle: 'Rides at each station',
    categories: 'Dashboard!A27:A30',
    series: [{ name: 'Rides', values: 'Dashboard!B27:B30' }],
  });
  await expect(page.getByText('There is no chart here.')).toHaveCount(0);

  // And the way the skill tries it.
  const values = [
    { filter: 'Station', value: 'Mill Lane' },
    { filter: 'Period', value: { from: '2026-03-01', to: '2026-04-19' } },
  ];
  const chosen = await call('set_filter', { values });
  expect(chosen.tiles.filter((t) => t.problem)).toEqual([]);
  await expect(figure(page, 'Rides')).toHaveText('1,255');
  await expect(tile(page, 'Every count').getByRole('row')).toHaveCount(9);
  await call('set_filter', { values: values.map((one) => ({ ...one, value: 'All' })) });
  await expect(figure(page, 'Rides')).toHaveText('17,692');
  const { findings } = await call('audit', {});
  expect(findings.map((found) => found.rule)).toEqual(['input-without-source']);
  await page.screenshot({ path: test.info().outputPath('built.png'), fullPage: true });
  await engine.stop();
});
