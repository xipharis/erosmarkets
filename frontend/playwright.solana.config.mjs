// CP12: Playwright on the local Solana stack (R12 Journeys A and B). Run through scripts/solana-e2e.sh, which starts
// the private validator stack and the app in test mode (EROS_E2E_SOLANA=1: local disposable wallet, no Privy).
import { defineConfig } from '@playwright/test';
import path from 'node:path';

if (!process.env.EROS_E2E_BASE_URL || !process.env.EROS_SOLANA_DEV_DIR) throw new Error('Run scripts/solana-e2e.sh (it starts the local Solana stack).');
const live = process.env.EROS_LIVE_PRIVY === '1';
if (live && process.env.CI) throw new Error('Live Privy trading is a manual check; unset EROS_LIVE_PRIVY in CI.');
const out = path.resolve(import.meta.dirname, '../artifacts/port/CP12/playwright/solana');
export default defineConfig({
  testDir: './e2e/solana', workers: 1, fullyParallel: false, retries: 0,
  testMatch: live ? '**/delegated-live.spec.mjs' : '**/journeys.spec.mjs',
  testIgnore: live ? [] : ['**/delegated-live.spec.mjs'],
  timeout: 900_000, expect: { timeout: 120_000 },
  outputDir: path.join(out, 'results'),
  reporter: [['list'], ['json', { outputFile: path.join(out, 'report.json') }]],
  use: { baseURL: process.env.EROS_E2E_BASE_URL, viewport: { width: 1440, height: 1000 }, trace: 'retain-on-failure', screenshot: 'only-on-failure' },
});
