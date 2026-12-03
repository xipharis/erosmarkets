// CP12 visual diff, EVM side: the market page and ticket layout on the EVM fixture, with no wallet connected (the
// Solana Journey A captures the same page in the same state). Compared by scripts/compare-layout.mjs.
import { test, expect } from '@playwright/test';
import { demo, syncClock } from '../support/fixture.mjs';
import { captureLayout } from '../support/layout.mjs';

test('market page and ticket layout (visual diff input)', async ({ page }) => {
  await syncClock(page);
  await page.goto(`/m/${demo.engine}`);
  const got = page.getByRole('button', { name: 'Got it', exact: true });
  await expect(got).toBeVisible();
  await got.click();
  await expect(page.locator('[aria-label="Order ticket"]')).toBeVisible();
  await captureLayout(page, 'evm');
});
