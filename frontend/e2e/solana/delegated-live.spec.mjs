// CP12 task 8, live: delegated (Privy server-signed) trading on the local Solana stack with the owner's real Privy app.
// Opt-in only (EROS_LIVE_PRIVY=1); it is skipped in the normal Solana e2e run, which uses the local test wallet.
//
// Needs (all in git-ignored frontend/.env.local, never printed): the PRIVY_SOLANA_* app, signer, policy and
// authorization-key values; SOLANA_AUTOMATION_CONFIG; EROS_TEST_LOGIN_EMAIL / EROS_TEST_LOGIN_CODE (a Privy test
// account with a fixed code). Run against the dev app, which uses real Privy (not the e2e test wallet):
//   scripts/solana-dev-stack.sh   (then rewrite the automation config's rpcUrl to tmp/solana-dev/stack.json's)
//   scripts/solana-dev-app.sh
//   EROS_LIVE_PRIVY=1 EROS_SOLANA_DEV_DIR=../tmp/solana-dev EROS_E2E_BASE_URL=http://localhost:3000 \
//     npx playwright test -c playwright.solana.config.mjs e2e/solana/delegated-live.spec.mjs
//
// Journey: log in → faucet (SOL, 1,000 tUSDC) → fund 100 → grant the trade signer → limit buy 1 claim at 0.490 with
// "Use Privy one-click trading" → the order rests on chain, placed by a transaction the SERVER submitted (the /api/trade
// response's signature) whose fee payer and only signer is the user's wallet → cancel → revoke → the server reports
// the signer not granted and the ticket no longer offers one-click trading.
// Expected values are hand values (tick 490, 1 claim = 1,000 lots, 100 tUSDC funded); chain reads use the SDK, not
// the app.
import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { address, createSolanaRpc, getAddressEncoder, getProgramDerivedAddress } from '@solana/kit';
import * as engine from '@eros/solana-clients/engine';
import { decodeBookOrders } from '@eros/solana-clients/layouts';

const live = process.env.EROS_LIVE_PRIVY === '1';
test.skip(!live, 'live Privy delegated trading is opt-in (EROS_LIVE_PRIVY=1)');

const env = live ? Object.fromEntries(readFileSync(new URL('../../.env.local', import.meta.url), 'utf8').split('\n')
  .filter((l) => /^EROS_TEST_LOGIN_/.test(l)).map((l) => [l.slice(0, l.indexOf('=')), l.slice(l.indexOf('=') + 1).trim().replace(/^["']|["']$/g, '')])) : {};
const dev = process.env.EROS_SOLANA_DEV_DIR ?? '';
const stack = live ? JSON.parse(readFileSync(join(dev, 'stack.json'), 'utf8')) : {};
const manifest = live ? JSON.parse(readFileSync(join(dev, 'public-manifest.solana.json'), 'utf8')) : { markets: [{}] };
const market = manifest.markets[0];
const rpc = live ? createSolanaRpc(stack.rpcUrl) : undefined;
const b64 = (s) => Uint8Array.from(Buffer.from(s, 'base64'));
const shot = (page, name) => page.screenshot({ path: `../artifacts/port/CP12/playwright/solana/live-${name}.png`, fullPage: true });
const until = async (fn, ok, ms = 120_000) => {
  const end = Date.now() + ms; let v;
  while (Date.now() < end) { v = await fn(); if (ok(v)) return v; await new Promise((r) => setTimeout(r, 1500)); }
  return v;
};

async function ordersOf(owner) {
  const seed = (a) => getAddressEncoder().encode(address(a));
  const [index] = await getProgramDerivedAddress({ programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, seeds: ['trader', seed(market.engine), seed(owner)] });
  const read = async (k) => { const r = await rpc.getAccountInfo(address(k), { encoding: 'base64', commitment: 'confirmed' }).send(); return r.value ? b64(r.value.data[0]) : undefined; };
  const indexData = await read(index);
  const traderId = indexData ? engine.getTraderIndexDecoder().decode(indexData).id : 0;
  return traderId ? decodeBookOrders(await read(market.book)).filter((o) => o.owner === traderId) : [];
}

/** The server's view of this wallet's grants (it reads the wallet's Privy additional signers live). */
const permissions = (page, wallet) => page.evaluate(async (w) => {
  const token = JSON.parse(localStorage.getItem('privy:token') ?? 'null');
  const r = await fetch(`/api/permissions?wallet=${w}`, { headers: { authorization: `Bearer ${token}` } });
  return { status: r.status, body: await r.json().catch(() => null) };
}, wallet);

test('Task 8 live: grant the Privy trade signer, a server-signed order rests on chain, cancel, revoke', async ({ page }) => {
  test.setTimeout(900_000);
  const status = (re) => expect(page.getByText(re).first()).toBeVisible({ timeout: 300_000 });
  await page.goto(`/m/${market.engine}`);
  const got = page.getByRole('button', { name: 'Got it', exact: true });
  if (await got.isVisible({ timeout: 30_000 }).catch(() => false)) await got.click();

  // Log in with the owner's Privy test account (fixed code; never printed).
  await page.getByRole('button', { name: /^log in$/i }).first().click();
  await page.locator('input[type="email"], input[placeholder*="email" i]').first().fill(env.EROS_TEST_LOGIN_EMAIL);
  await page.getByRole('button', { name: /submit/i }).click();
  const boxes = page.locator('input[autocomplete="one-time-code"], input[name^="code"], input[inputmode="numeric"]');
  await boxes.first().waitFor({ timeout: 60_000 });
  const n = await boxes.count(), code = env.EROS_TEST_LOGIN_CODE;
  if (n > 1) for (let i = 0; i < Math.min(n, code.length); i++) await boxes.nth(i).fill(code[i]); else await boxes.first().fill(code);
  const walletButton = page.getByRole('button', { name: /^Manage wallet / });
  await expect(walletButton.first()).toBeVisible({ timeout: 120_000 });
  const wallet = (await walletButton.first().getAttribute('aria-label')).replace('Manage wallet ', '');

  // Faucet: SOL for fees, 1,000 tUSDC.
  for (const kind of ['sol', 'usdc']) {
    const r = await page.evaluate(async ([w, k]) => { const x = await fetch('/api/solana-faucet', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ address: w, kind: k }) }); return { ok: x.ok, body: await x.text() }; }, [wallet, kind]);
    expect(r.ok, `${kind} faucet: ${r.body.slice(0, 200)}`).toBe(true);
  }
  const lamports = await until(async () => (await rpc.getBalance(address(wallet), { commitment: 'confirmed' }).send()).value, (v) => v >= 10_000_000n);
  expect(lamports >= 10_000_000n).toBe(true); // the automation config's minimum balance (0.01 SOL)

  // Fund 100 tUSDC (wallet-signed, as Journey B).
  const collateral = page.getByRole('main', { name: 'Trading terminal' }).getByRole('region', { name: 'Account', exact: true }).locator('details').filter({ hasText: 'Manage collateral' });
  await expect(collateral).toBeVisible({ timeout: 120_000 });
  if (await collateral.getAttribute('open') === null) await collateral.locator('summary').click();
  await page.getByLabel(/amount \(tusdc\)/i).fill('100');
  await page.getByRole('button', { name: /^fund collateral$/i }).click();
  await status(/fund market confirmed/i);
  await shot(page, '1-funded');

  // Grant the trade signer from the wallet panel.
  let p = await permissions(page, wallet);
  expect(p.status, JSON.stringify(p.body)).toBe(200);
  expect(p.body.configured).toBe(true);
  expect(p.body.modes.find((m) => m.mode === 'trade')?.granted).toBe(false);
  await walletButton.first().click();
  const panel = page.locator('details').filter({ hasText: 'Background permissions' });
  if (await panel.getAttribute('open') === null) await panel.locator('summary').click();
  const trade = panel.locator('div.border', { hasText: /trade/i }).first();
  await trade.getByRole('checkbox').check();
  await trade.getByRole('button', { name: /^grant permission$/i }).click();
  await expect(trade.getByText('Granted', { exact: true })).toBeVisible({ timeout: 120_000 });
  p = await permissions(page, wallet);
  expect(p.body.modes.find((m) => m.mode === 'trade')?.granted).toBe(true);
  await shot(page, '2-granted');
  await page.keyboard.press('Escape');

  // One-click limit buy, 1 claim at 0.490: submitted and signed by the server through Privy.
  const ticket = page.locator('section[aria-label="Order ticket"]');
  await ticket.getByRole('button', { name: /^order type/i }).click();
  await ticket.getByRole('radio', { name: /^limit/i }).click();
  await ticket.getByLabel(/^yes price$/i).fill('0.490');
  await ticket.getByLabel(/^size \(claims\)$/i).fill('1');
  const oneClick = ticket.getByLabel(/use privy one-click trading/i);
  await expect(oneClick).toBeVisible();
  await oneClick.check();
  const responses = [];
  page.on('response', async (r) => { if (r.url().endsWith('/api/trade') && r.request().method() === 'POST') responses.push(await r.json().catch(() => null)); });
  await ticket.getByRole('button', { name: /^long yes$/i }).click();
  await status(/place order confirmed|order confirmed/i);
  const signature = responses.map((r) => r?.signature).find(Boolean);
  expect(signature, JSON.stringify(responses)).toBeTruthy();
  const tx = await until(() => rpc.getTransaction(signature, { commitment: 'confirmed', encoding: 'json', maxSupportedTransactionVersion: 0 }).send(), (v) => !!v);
  expect(tx.meta.err).toBeNull();
  expect(tx.transaction.message.header.numRequiredSignatures).toBe(1);
  expect(tx.transaction.message.accountKeys[0]).toBe(wallet); // fee payer and only signer: the user's wallet
  const orders = await until(() => ordersOf(wallet), (o) => o.length === 1);
  expect(orders.map((o) => ({ tick: o.tick, size: o.size, isBuy: o.isBuy }))).toEqual([{ tick: 490, size: 1_000n, isBuy: true }]);
  await shot(page, '3-delegated-order');

  // Cancel (wallet path), then revoke.
  await page.getByRole('tab', { name: /^open orders/i }).or(page.getByRole('button', { name: /^open orders/i })).first().click();
  await page.getByRole('button', { name: `Cancel order ${orders[0].orderId}` }).click();
  await expect.poll(async () => (await ordersOf(wallet)).length, { timeout: 300_000 }).toBe(0);
  await walletButton.first().click();
  if (await panel.getAttribute('open') === null) await panel.locator('summary').click();
  await panel.getByRole('button', { name: /^revoke all additional signers$/i }).click();
  await expect(trade.getByRole('button', { name: /^grant permission$/i })).toBeVisible({ timeout: 120_000 });
  p = await permissions(page, wallet);
  expect(p.body.modes.find((m) => m.mode === 'trade')?.granted).toBe(false);
  await page.keyboard.press('Escape');
  await expect(ticket.getByLabel(/use privy one-click trading/i)).toHaveCount(0, { timeout: 60_000 });
  await shot(page, '4-revoked');
});
