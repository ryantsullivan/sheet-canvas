import { expect, test } from '@playwright/test';
import { PATTERNS } from '../gallery/patterns';
import { defineAxeCheck, definePatternScreenshots } from './harness';

definePatternScreenshots(test, { patterns: PATTERNS });
defineAxeCheck(test);

test('a suggestion that is out of date says why, and can only be rejected', async ({ page }) => {
  await page.goto('/?theme=light');
  const card = page.getByRole('article', { name: 'Suggestion from AI, Regions, page 2' });
  await expect(
    card.getByRole('list', { name: 'What it changes' }).getByRole('listitem'),
  ).toHaveCount(2);
  const accept = card.getByRole('button', { name: /^Accept/ });
  await expect(accept).toBeDisabled();
  await expect(accept).toHaveAccessibleDescription(/The chart was changed since\./);
  await expect(card.getByRole('button', { name: /^Reject/ })).toBeEnabled();
});
