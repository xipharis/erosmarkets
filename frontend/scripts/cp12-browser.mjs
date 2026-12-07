// CP12 R12 hands-on check, Journey A (no wallet): markets list → a market page → docs → resolution → portfolio.
// Saves full-page screenshots and every console error/warning and failed request to artifacts/port/CP12/browser/<chain>/.
//   node scripts/cp12-browser.mjs <chain-label> [baseURL]
import { chromium } from '@playwright/test';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const label = process.argv[2] ?? 'solana';
const base = process.argv[3] ?? 'http://localhost:3000';
const out = resolve(import.meta.dirname, '../../artifacts/port/CP12/browser', label);
mkdirSync(out, { recursive: true });
const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1440, height: 1000 } });
const log = [];
page.on('console', (m) => { if (['error', 'warning'].includes(m.type())) log.push({ page: page.url(), type: m.type(), text: m.text().slice(0, 500) }); });
page.on('pageerror', (e) => log.push({ page: page.url(), type: 'pageerror', text: String(e).slice(0, 500) }));
page.on('requestfailed', (r) => log.push({ page: page.url(), type: 'requestfailed', text: `${r.url()} ${r.failure()?.errorText}` }));
page.on('response', (r) => { if (r.status() >= 400) log.push({ page: page.url(), type: `http ${r.status()}`, text: r.url() }); });

const steps = [];
async function visit(name, url, settle = 'main') {
  const t = Date.now();
  await page.goto(base + url, { waitUntil: 'domcontentloaded', timeout: 240_000 });
  await page.waitForSelector(settle, { timeout: 120_000 }).catch(() => {});
  await page.waitForTimeout(8_000); // let polling reads land
  await page.screenshot({ path: join(out, `${String(steps.length + 1).padStart(2, '0')}-${name}.png`), fullPage: true });
  steps.push({ name, url: page.url(), ms: Date.now() - t, text: (await page.locator('main').innerText().catch(() => '')).slice(0, 1500) });
}
await visit('markets', '/markets');
const href = await page.locator('a[href^="/m/"]').first().getAttribute('href').catch(() => null);
if (href) await visit('market', href); else steps.push({ name: 'market', error: 'no market link on /markets' });
await visit('docs', '/docs');
await visit('resolution', '/resolution');
await visit('portfolio', '/portfolio');
await browser.close();
writeFileSync(join(out, 'journey-a.json'), JSON.stringify({ base, steps, console: log }, null, 2) + '\n');
console.log(JSON.stringify({ steps: steps.map((s) => ({ name: s.name, url: s.url, ms: s.ms, error: s.error })), problems: log.length }, null, 1));
