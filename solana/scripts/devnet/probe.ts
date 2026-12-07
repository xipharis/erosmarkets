// CP14 diagnostics: read a live market's pricing inputs through the engine's view instructions (simulation only; nothing
// is signed or sent).   node --import tsx probe.ts <slug> [rpc]   (default rpc: the local router)
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { address, appendTransactionMessageInstruction, createNoopSigner, createSolanaRpc, createTransactionMessage, compileTransaction,
  getBase64EncodedWireTransaction, pipe, setTransactionMessageFeePayerSigner, setTransactionMessageLifetimeUsingBlockhash, type Instruction } from '@solana/kit';
import * as engine from '@eros/solana-clients/engine';
import { REPO } from './src/env.ts';
import { marketIdOf } from './src/market.ts';

const [slug, rpcUrl = 'http://127.0.0.1:18999'] = process.argv.slice(2);
if (!slug) throw new Error('probe.ts <slug> [rpc]');
const man = JSON.parse(readFileSync(join(REPO, 'tmp/devnet/devnet/public-manifest.solana.json'), 'utf8'));
const row = man.markets.find((m: { marketId: string }) => m.marketId === Buffer.from(marketIdOf(slug)).toString('hex'));
const core = { market: address(row.engine), traders: address(row.traders), observations: address(row.observations), reserve: address(row.reserve) };
const rpc = createSolanaRpc(rpcUrl);
const payer = createNoopSigner(address(man.programs.engine.upgradeAuthority ?? row.engine));
const json = (v: unknown) => JSON.stringify(v, (_, x) => (typeof x === 'bigint' ? x.toString() : x instanceof Uint8Array ? Buffer.from(x).toString('hex') : x));

async function view<T>(name: string, ix: Instruction, decoder: { decode(b: Uint8Array): T }) {
  const { value: blockhash } = await rpc.getLatestBlockhash().send();
  const tx = compileTransaction(pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageFeePayerSigner(payer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(blockhash, m), (m) => appendTransactionMessageInstruction(ix, m)));
  const r = await rpc.simulateTransaction(getBase64EncodedWireTransaction(tx), { encoding: 'base64', sigVerify: false, replaceRecentBlockhash: true }).send();
  if (r.value.err || !r.value.returnData) { console.log(name, 'ERR', json(r.value.err), (r.value.logs ?? []).slice(-2).join(' | ')); return; }
  console.log(name, json(decoder.decode(Buffer.from(r.value.returnData.data[0], 'base64'))));
}

const { value: slot } = { value: await rpc.getSlot().send() };
const now = BigInt((await rpc.getBlockTime(slot).send()) ?? 0n);
console.log('chain time', now.toString());
await view('price_ready', engine.getViewPriceReadyInstruction(core), engine.getViewPriceReadyReturnDecoder());
await view('freshness', engine.getViewFreshnessInstruction(core), engine.getViewFreshnessReturnDecoder());
await view('index_twap', engine.getViewIndexTwapInstruction({ ...core, end: now }), engine.getViewIndexTwapReturnDecoder());
await view('basis_twap', engine.getViewBasisTwapInstruction({ ...core, end: now }), engine.getViewBasisTwapReturnDecoder());
await view('perp_twap', engine.getViewPerpTwapInstruction({ ...core, end: now }), engine.getViewPerpTwapReturnDecoder());
await view('risk_context', engine.getViewRiskContextInstruction(core), engine.getViewRiskContextReturnDecoder());
await view('book_depth', engine.getViewBookDepthInstruction({ ...core, book: address(row.book) }), engine.getViewBookDepthReturnDecoder());
await view('current_stage', engine.getViewCurrentStageInstruction(core), engine.getViewCurrentStageReturnDecoder());
