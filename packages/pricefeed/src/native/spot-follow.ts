// CP14 (owner, 2026-12-06, option A): the Solana spot maker's centre follows net YES demand, as the Monad native maker
// did (scripts/native-spot/maker.ts: "no probability model; fair moves only with net demand"). Demand is the change in
// what our makers hold, in lots (0.001 claim): the spot maker's YES minus NO tokens (spot fills), plus the perp makers'
// combined position (perp fills, which the Monad maker never saw). When others buy YES our makers hold less YES, so
// demand = previous holding − current holding. The centre moves STEP ticks per PER_LOTS of demand (half away from zero;
// followPolicy: one quote level per level's lots, owner 2026-12-07), at most MAX_MOVE per round, within [MIN_TICK, 1000 − MIN_TICK]. Demand worth less than a tick is not dropped: the
// unspent part carries to the next round (kept as lots × STEP, so nothing is rounded twice), bounded by one round's
// maximum move so a centre held at the range edge cannot store up unlimited pressure. Integer arithmetic only.
import { existsSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { address, appendTransactionMessageInstruction, compileTransaction, createNoopSigner, createSolanaRpc, createTransactionMessage,
  getAddressEncoder, getBase64EncodedWireTransaction, getProgramDerivedAddress, pipe, setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash, type Address } from '@solana/kit';
import * as engine from '@eros/solana-clients/engine';

export type FollowPolicy = { openTick: bigint; stepTicks: bigint; perLots: bigint; maxMoveTicks: bigint; minTick: bigint };
export type FollowState = { fair: bigint; heldLots: bigint; carry?: bigint };

/** The follow policy matching a quote ladder: one level's lots of demand moves the centre one level, and a round moves at
 *  most one side's span, so the re-centred best ask lands where a taker's walk up the ladder left it. */
export function followPolicy(openTick: bigint, q: { lots: bigint; levels: bigint; levelTicks: bigint }, minTick: bigint): FollowPolicy {
  return { openTick, stepTicks: q.levelTicks, perLots: q.lots, maxMoveTicks: q.levels * q.levelTicks, minTick };
}

const divRound = (a: bigint, b: bigint) => { const q = (2n * (a < 0n ? -a : a) + b) / (2n * b); return a < 0n ? -q : q; };

/** The next centre; a first round (no state) starts at the opening tick and records the current holding. */
export function nextFair(prev: FollowState | undefined, heldLots: bigint, p: FollowPolicy): Required<FollowState> & { demandLots: bigint; move: bigint } {
  if (!prev) return { fair: p.openTick, heldLots, carry: 0n, demandLots: 0n, move: 0n };
  const demandLots = prev.heldLots - heldLots;
  const pending = (prev.carry ?? 0n) + demandLots * p.stepTicks;   // in lots × STEP; one tick is PER_LOTS of these
  let move = divRound(pending, p.perLots);
  if (move > p.maxMoveTicks) move = p.maxMoveTicks; else if (move < -p.maxMoveTicks) move = -p.maxMoveTicks;
  let fair = prev.fair + move;
  if (fair < p.minTick) fair = p.minTick; else if (fair > 1000n - p.minTick) fair = 1000n - p.minTick;
  const bound = p.maxMoveTicks * p.perLots;
  let carry = pending - (fair - prev.fair) * p.perLots;
  if (carry > bound) carry = bound; else if (carry < -bound) carry = -bound;
  return { fair, heldLots, carry, demandLots, move: fair - prev.fair };
}

export function loadFollow(file: string): FollowState | undefined {
  if (!existsSync(file)) return undefined;
  const s = JSON.parse(readFileSync(file, 'utf8')) as { fair: string; heldLots: string; carry?: string };
  return { fair: BigInt(s.fair), heldLots: BigInt(s.heldLots), carry: BigInt(s.carry ?? '0') };
}
export function saveFollow(file: string, s: FollowState) {
  writeFileSync(file + '.tmp', JSON.stringify({ fair: s.fair.toString(), heldLots: s.heldLots.toString(), carry: (s.carry ?? 0n).toString() }) + '\n', { mode: 0o600 });
  renameSync(file + '.tmp', file);
}

const signed256 = (b: Uint8Array) => { let x = 0n; for (let i = b.length - 1; i >= 0; i--) x = (x << 8n) | BigInt(b[i]!); return b[b.length - 1]! & 0x80 ? x - (1n << BigInt(8 * b.length)) : x; };

/** Sum of the perp positions (lots) of `owners` in this market, read by simulating the engine's account view. */
export async function perpPositionLots(rpcUrl: string, core: { market: string; traders: string; observations: string; reserve: string }, owners: string[]) {
  const rpc = createSolanaRpc(rpcUrl), enc = getAddressEncoder();
  let total = 0n;
  for (const owner of owners) {
    const [index] = await getProgramDerivedAddress({ programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS,
      seeds: ['trader', enc.encode(address(core.market)), enc.encode(address(owner))] });
    const acct = await rpc.getAccountInfo(index, { encoding: 'base64', commitment: 'confirmed' }).send();
    if (!acct.value) continue; // never traded: no position
    if (acct.value.owner !== engine.EROS_ENGINE_PROGRAM_ADDRESS) throw new Error('TRADER_INDEX_OWNER_MISMATCH');
    const id = engine.getTraderIndexDecoder().decode(Buffer.from(acct.value.data[0], 'base64')).id;
    const ix = engine.getViewPreviewAccountInstruction({ market: address(core.market), traders: address(core.traders),
      observations: address(core.observations), reserve: address(core.reserve), trader: id });
    const { value: blockhash } = await rpc.getLatestBlockhash().send();
    const tx = compileTransaction(pipe(createTransactionMessage({ version: 0 }), m => setTransactionMessageFeePayerSigner(createNoopSigner(owner as Address), m),
      m => setTransactionMessageLifetimeUsingBlockhash(blockhash, m), m => appendTransactionMessageInstruction(ix, m)));
    const r = await rpc.simulateTransaction(getBase64EncodedWireTransaction(tx), { encoding: 'base64', sigVerify: false, replaceRecentBlockhash: true, commitment: 'confirmed' }).send();
    if (r.value.err || !r.value.returnData) throw new Error('PERP_POSITION_UNAVAILABLE');
    const preview = engine.getViewPreviewAccountReturnDecoder().decode(Buffer.from(r.value.returnData.data[0], 'base64'));
    total += signed256(Uint8Array.from(preview.positionLots));
  }
  return total;
}
