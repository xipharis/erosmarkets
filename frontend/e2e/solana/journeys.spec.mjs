// CP12 R12 on the local Solana stack, automated (TESTING.md Journeys A and B). The app runs in test mode
// (EROS_E2E_SOLANA=1): a disposable keypair held by this process signs exactly the bytes the app hands it, as Privy's
// `signTransaction` does; no key enters the page. After each Journey B step the UI's numbers are compared with an
// on-chain read made with the SDK (generated decoders, engine `view_*` simulations), never with the app's own reads.
//
// Expected values, by hand:
//   faucet: the dev-stack faucet sends 1,000 test USDC (1,000,000,000 atoms) and 2 SOL;
//   fund 100: wallet 900 USDC, market cash 100 USDC = 100,000,000 atoms = 100,000,000 · 10^18 Q;
//   limit buy 1 claim at 0.490: one live bid of 1,000 lots at tick 490 under this trader, and position 0;
//   cancel: that order is gone; market buy 1 claim: position = the filled lots the UI reports (claims · 1,000);
//   close: position 0 and every remaining atom released and withdrawn (market cash 0, free vault 0). The wallet's
//   final balance is not a hand figure: market cash accrues funding and premium every second while the position is
//   open (spec DEC-02/03), so it is checked as UI = chain (the Balances panel against the SDK read), as at each step.
// Not covered here (needs Privy, as on EVM): the faucet *button* lives in the Privy wallet dialog, so the test calls
// the same route it calls (/api/solana-faucet) from the page; the button itself is in the hand-run Journey B.
import { test, expect } from '@playwright/test';
import { captureLayout } from '../support/layout.mjs';
import { readFileSync, mkdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { address, createSolanaRpc, generateKeyPairSigner, getTransactionDecoder, getTransactionEncoder, getU256Decoder, signTransaction } from '@solana/kit';
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import { getSetComputeUnitLimitInstruction } from '@solana-program/compute-budget';
import * as engine from '@eros/solana-clients/engine';
import { decodeBookOrders } from '@eros/solana-clients/layouts';

const dev = process.env.EROS_SOLANA_DEV_DIR;
const stack = JSON.parse(readFileSync(join(dev, 'stack.json'), 'utf8'));
const manifest = JSON.parse(readFileSync(join(dev, 'public-manifest.solana.json'), 'utf8'));
const market = manifest.markets[0];
const shots = resolve(import.meta.dirname, '../../../artifacts/port/CP12/playwright/solana');
mkdirSync(shots, { recursive: true });
const rpc = createSolanaRpc(stack.rpcUrl);
const Q = 10n ** 18n, ATOMS = 1_000_000n;
const u256 = (b) => getU256Decoder().decode(Uint8Array.from(b));
const i256 = (b) => { const v = u256(b); return v >= 1n << 255n ? v - (1n << 256n) : v; };
const b64 = (s) => Uint8Array.from(Buffer.from(s, 'base64'));

/** Known console noise: EVM-only API routes answer 404 on the Solana build by design (src/proxy.ts). */
const known = (text) => /status of 404/.test(text);

async function watch(page) {
  const problems = [];
  page.on('pageerror', (e) => problems.push(`pageerror: ${e.message}`));
  page.on('console', (m) => { if (m.type() === 'error' && !known(m.text())) problems.push(m.text().slice(0, 300)); });
  return problems;
}
async function dismiss(page) {
  const got = page.getByRole('button', { name: 'Got it', exact: true });
  if (await got.isVisible({ timeout: 30_000 }).catch(() => false)) await got.click();
}
/** The UI's own format (lib/units atomsToUsdc, 2 dp), rewritten here so the check does not import the code under test. */
const usdc = (atoms) => `${(atoms / ATOMS).toLocaleString('en-US')}.${String(atoms % ATOMS).padStart(6, '0').slice(0, 2)}`;
const balance = (page, k) => page.locator('section[aria-label="Account"] dl > div', { has: page.locator('dt', { hasText: new RegExp(`^${k}$`) }) }).locator('dd');
async function uiMatchesChain(page, s) {
  await expect(balance(page, 'Wallet')).toHaveText(usdc(s.wallet));
  await expect(balance(page, 'Free vault')).toHaveText(usdc(s.free));
}
const shot = (page, name) => page.screenshot({ path: join(shots, `${name}.png`), fullPage: true });

// ---------- SDK reads (independent of the app) ----------
const account = async (key) => {
  const r = await rpc.getAccountInfo(address(key), { encoding: 'base64', commitment: 'confirmed' }).send();
  return r.value ? b64(r.value.data[0]) : undefined;
};
async function chainState(owner) {
  const [index] = await (async () => { const t = await traderAccounts(owner); return [t.traderIndex]; })();
  const ata = (await findAssociatedTokenPda({ owner: address(owner), mint: address(manifest.mints.collateral.address), tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0];
  const tokenData = await account(ata);
  const wallet = tokenData ? new DataView(tokenData.buffer, tokenData.byteOffset).getBigUint64(64, true) : 0n;
  const [vaultAccount] = await engine.findVaultAccountPda({ owner: address(owner) });
  const vaultData = await account(vaultAccount);
  const free = vaultData ? engine.getVaultAccountDecoder().decode(vaultData).freeAtoms.reduce((s, x, i) => s | (BigInt(x) << BigInt(64 * i)), 0n) : 0n;
  const indexData = await account(index);
  const traderId = indexData ? engine.getTraderIndexDecoder().decode(indexData).id : 0;
  let preview;
  if (traderId) preview = await view(engine.getViewPreviewAccountInstruction({ ...core(), trader: traderId }), engine.getViewPreviewAccountReturnDecoder(), owner);
  const orders = decodeBookOrders(await account(market.book)).filter((o) => traderId && o.owner === traderId);
  return { wallet, free, traderId, cashQ: preview ? i256(preview.cashQ) : 0n, positionLots: preview ? i256(preview.positionLots) : 0n, orders };
}
const core = () => ({ market: address(market.engine), traders: address(market.traders), observations: address(market.observations), reserve: address(market.reserve) });
async function traderAccounts(owner) {
  const { getProgramDerivedAddress, getAddressEncoder } = await import('@solana/kit');
  const seed = (a) => getAddressEncoder().encode(address(a));
  const [traderIndex] = await getProgramDerivedAddress({ programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, seeds: ['trader', seed(market.engine), seed(owner)] });
  return { traderIndex };
}
/** An engine view by simulation (unsigned; fee payer = the wallet, which holds SOL after the faucet). With the
 *  transaction maximum of 1.4M CU, as the app's `simulateView` (view_preview_account measures ≈ 412k CU, over the
 *  200k default). */
async function view(ix, decoder, payer) {
  const { appendTransactionMessageInstructions, compileTransaction, createTransactionMessage, getBase64EncodedWireTransaction, pipe,
    setTransactionMessageFeePayer, setTransactionMessageLifetimeUsingBlockhash } = await import('@solana/kit');
  const { value: lifetime } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
  const tx = compileTransaction(pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageFeePayer(address(payer), m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(lifetime, m), (m) => appendTransactionMessageInstructions([getSetComputeUnitLimitInstruction({ units: 1_400_000 }), ix], m)));
  const sim = await rpc.simulateTransaction(getBase64EncodedWireTransaction(tx), { encoding: 'base64', sigVerify: false, replaceRecentBlockhash: true, commitment: 'confirmed' }).send();
  if (sim.value.err || !sim.value.returnData) throw new Error(`view failed: ${JSON.stringify(sim.value.err, (_, v) => (typeof v === 'bigint' ? v.toString() : v))} ${sim.value.logs?.slice(-3)}`);
  return decoder.decode(b64(sim.value.returnData.data[0]));
}
const until = async (fn, ok, ms = 120_000) => {
  const end = Date.now() + ms; let v;
  while (Date.now() < end) { v = await fn(); if (ok(v)) return v; await new Promise((r) => setTimeout(r, 1500)); }
  return v;
};

test('Journey A: markets, market, docs, resolution and portfolio render on Solana without console errors', async ({ page }) => {
  const problems = await watch(page);
  await page.goto('/markets'); await dismiss(page);
  await expect(page.getByRole('heading', { name: /markets/i }).first()).toBeVisible();
  await expect(page.getByText('Solana localnet').first()).toBeVisible();
  await shot(page, 'a1-markets');
  await page.locator(`a[href="/m/${market.engine}"]`).first().click();
  await expect(page.getByRole('region', { name: 'Order ticket' }).or(page.locator('section[aria-label="Order ticket"]'))).toBeVisible();
  // The book panel's best bid and ask equal the book account read with the SDK (ticks are thousandths).
  const book = decodeBookOrders(await account(market.book));
  const bestBid = Math.max(...book.filter((o) => o.isBuy).map((o) => o.tick)), bestAsk = Math.min(...book.filter((o) => !o.isBuy).map((o) => o.tick));
  const price = (t) => `0.${String(t).padStart(3, '0')}`;
  await expect(page.getByRole('button', { name: `Use bid price ${price(bestBid)}` })).toBeVisible();
  await expect(page.getByRole('button', { name: `Use ask price ${price(bestAsk)}` })).toBeVisible();
  await shot(page, 'a2-market');
  await captureLayout(page, 'solana');
  for (const [path, name] of [['/docs', 'a3-docs'], ['/resolution', 'a4-resolution'], ['/portfolio', 'a5-portfolio']]) {
    await page.goto(path);
    // Each page's top heading (docs and portfolio render no <main> landmark, on EVM too).
    await expect(page.getByRole('heading', { level: 1 }).first()).toBeVisible();
    await page.waitForTimeout(8_000);
    await shot(page, name);
  }
  expect(problems, problems.join('\n')).toEqual([]);
});

test('Journey B: faucet, fund, limit order, cancel, crossing fill, close and withdraw, checked on chain', async ({ page }) => {
  const problems = await watch(page);
  const wallet = await generateKeyPairSigner();
  let signs = 0;
  await page.exposeBinding('__erosSolanaAddress', async () => wallet.address);
  await page.exposeBinding('__erosSolanaSign', async (_s, wire) => {
    signs++;
    const signed = await signTransaction([wallet.keyPair], getTransactionDecoder().decode(b64(wire)));
    return Buffer.from(getTransactionEncoder().encode(signed)).toString('base64');
  });
  const ticket = page.locator('section[aria-label="Order ticket"]');
  const status = (re) => expect(page.getByText(re).first()).toBeVisible({ timeout: 300_000 });

  await page.goto(`/m/${market.engine}`); await dismiss(page);
  await page.getByRole('button', { name: /^log in$/i }).first().click();
  await expect(page.getByRole('button', { name: `Manage wallet ${wallet.address}` })).toBeVisible();

  // 1. Faucet.
  const faucet = await page.evaluate(async (owner) => {
    const r = await fetch('/api/solana-faucet', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ address: owner, kind: 'usdc' }) });
    return { ok: r.ok, body: await r.json().catch(() => null) };
  }, wallet.address);
  expect(faucet.ok, JSON.stringify(faucet.body)).toBe(true);
  let s = await until(() => chainState(wallet.address), (v) => v.wallet === 1_000n * ATOMS);
  expect(s.wallet).toBe(1_000n * ATOMS);
  await uiMatchesChain(page, s);
  await shot(page, 'b1-faucet');

  // 2. Fund 100.
  // Open on first use: the panel starts open for an unfunded account, so a click would close it (as the EVM spec).
  const collateral = page.getByRole('main', { name: 'Trading terminal' }).getByRole('region', { name: 'Account', exact: true }).locator('details').filter({ hasText: 'Manage collateral' });
  await expect(collateral).toBeVisible();
  if (await collateral.getAttribute('open') === null) await collateral.locator('summary').click();
  await page.getByLabel(/amount \(tusdc\)/i).fill('100');
  await page.getByRole('button', { name: /^fund collateral$/i }).click();
  await status(/fund market confirmed/i);
  s = await chainState(wallet.address);
  expect(s.wallet).toBe(900n * ATOMS);
  expect(s.cashQ).toBe(100n * ATOMS * Q);
  await uiMatchesChain(page, s);
  await shot(page, 'b2-fund');

  // 3. Passive limit buy, 1 claim at 0.490.
  await ticket.getByRole('button', { name: /^order type/i }).click();
  await ticket.getByRole('radio', { name: /^limit/i }).click();
  await ticket.getByLabel(/^yes price$/i).fill('0.490');
  await ticket.getByLabel(/^size \(claims\)$/i).fill('1');
  await ticket.getByRole('button', { name: /^long yes$/i }).click();
  await status(/resting 1\.000 claims \(order \d+\)/i);
  const orderId = Number((await page.getByText(/resting 1\.000 claims \(order \d+\)/i).first().innerText()).match(/order (\d+)/)[1]);
  s = await chainState(wallet.address);
  expect(s.orders.map((o) => ({ id: o.orderId, tick: o.tick, size: o.size, isBuy: o.isBuy }))).toEqual([{ id: orderId, tick: 490, size: 1_000n, isBuy: true }]);
  expect(s.positionLots).toBe(0n);
  await page.getByRole('tab', { name: /^open orders/i }).or(page.getByRole('button', { name: /^open orders/i })).first().click();
  await expect(page.getByRole('button', { name: `Cancel order ${orderId}` })).toBeVisible();
  await shot(page, 'b3-limit-rests');

  // 4. Cancel.
  await page.getByRole('button', { name: `Cancel order ${orderId}` }).click();
  await status(new RegExp(`cancel order ${orderId} confirmed`, 'i'));
  s = await chainState(wallet.address);
  expect(s.orders).toEqual([]);
  await expect(page.getByText('No open orders.')).toBeVisible();
  await shot(page, 'b4-cancel');

  // 5. Crossing order: market buy 1 claim.
  await ticket.getByRole('button', { name: /^order type/i }).click();
  await ticket.getByRole('radio', { name: /^market/i }).click();
  await ticket.getByLabel(/^size \(claims\)$/i).fill('1');
  await ticket.getByRole('button', { name: /^long yes$/i }).click();
  await status(/filled \d+\.\d{3} claims at avg 0\.\d{3}/i);
  const [, boughtClaims] = (await page.getByText(/filled \d+\.\d{3} claims at avg 0\.\d{3}/i).first().innerText()).match(/filled (\d+\.\d{3}) claims at avg (0\.\d{3})/i);
  const boughtLots = BigInt(Math.round(Number(boughtClaims) * 1000));
  s = await chainState(wallet.address);
  expect(s.positionLots).toBe(boughtLots);
  await shot(page, 'b5-fill');

  // 6–7. Close (sells the position at the book), then the app releases and withdraws everything to the wallet.
  await page.getByRole('tab', { name: /^position$/i }).or(page.getByRole('button', { name: /^position$/i })).first().click();
  await page.getByRole('button', { name: /^close position$/i }).first().click();
  await ticket.getByRole('button', { name: /^close position$/i }).click();
  await status(/position closed\. funds returned to your wallet\./i);
  s = await chainState(wallet.address);
  expect(s.positionLots).toBe(0n);
  expect(s.cashQ).toBe(0n);
  expect(s.free).toBe(0n);
  expect(s.wallet > 900n * ATOMS, 'the market balance came back to the wallet').toBe(true);
  await uiMatchesChain(page, s);
  await shot(page, 'b6-close-withdraw');
  // fund = deposit + allocate (2; no approve on Solana), limit 1, cancel 1, market buy 1, close 1, release + withdraw 2.
  expect(signs).toBe(8);
  expect(problems, problems.join('\n')).toEqual([]);
});
