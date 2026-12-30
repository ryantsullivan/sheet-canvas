// The menus of the top bar, as a person opens them.
import type { Page } from '@playwright/test';

export const exportButton = (page: Page) =>
  page.getByRole('button', { name: 'Export', exact: true });

/** Presses Export, and what the file is to be. */
export async function exportAs(page: Page, what: string) {
  await exportButton(page).click();
  await page.getByRole('menuitem', { name: what }).click();
}
export const exportExcel = (page: Page) => exportAs(page, 'Workbook as an Excel file');

export const claudeMenu = (page: Page) => page.getByRole('button', { name: /^AI\b/ }).first();

/** Opens the check of the workbook, from the menu beside Review. */
export async function openCheck(page: Page) {
  await page.getByRole('button', { name: 'More for the review' }).click();
  await page.getByRole('menuitemcheckbox', { name: 'Check the workbook' }).click();
}

/** Opens View, and the walkthroughs that are kept with the workbook. */
export async function openWalkthroughs(page: Page) {
  await page.getByRole('button', { name: 'View', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Walkthroughs' }).click();
}
