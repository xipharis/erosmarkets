// CP12 visual diff (don't-break rule): the market page and ticket must keep the same layout on both chains, apart
// from address formats. Each chain's Playwright run calls captureLayout on the market page. It saves screenshots
// and the boxes of the page's labelled regions (aria-labels from the shared components) to
// artifacts/port/CP12/visual/<chain>/; scripts/compare-layout.mjs compares the two chains.
import { mkdirSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

export const REGIONS = ['Primary', 'Trading terminal', 'Order ticket', 'Trade direction and outcome', 'Order type', 'Target leverage',
  'Order effect and estimate', 'Outcome price chart', 'Chart time range', 'Your money in this market', 'Trading activity'];

export async function captureLayout(page, chain) {
  const dir = resolve(import.meta.dirname, '../../../artifacts/port/CP12/visual', chain);
  mkdirSync(dir, { recursive: true });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.waitForTimeout(1_500);
  const boxes = await page.evaluate((names) => Object.fromEntries(names.map((n) => {
    const el = document.querySelector(`[aria-label="${n}"]`);
    if (!el) return [n, null];
    const r = el.getBoundingClientRect();
    return [n, { x: Math.round(r.x + scrollX), y: Math.round(r.y + scrollY), width: Math.round(r.width), height: Math.round(r.height) }];
  })), REGIONS);
  writeFileSync(join(dir, 'layout.json'), JSON.stringify({ chain, viewport: { width: 1440, height: 900 }, boxes }, null, 2) + '\n');
  await page.screenshot({ path: join(dir, 'market-1440.png'), fullPage: true });
  await page.locator('[aria-label="Order ticket"]').screenshot({ path: join(dir, 'ticket-1440.png') });
  return boxes;
}
