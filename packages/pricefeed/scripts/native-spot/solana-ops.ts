#!/usr/bin/env node
// Invoke through scripts/native-market/solana-ops.sh. Its help lists arguments and signer roles.
import { resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { DexChain, readKeypair } from '../../dist/src/native/dex-chain.js';
import { envUint, NativeKeeper, quotes, breaker } from '../../dist/src/native/dex-keeper.js';
import { publish, listingRules } from '../../dist/src/native/dex-publisher.js';
import { SpotDesk } from '../../dist/src/native/dex-spot.js';
import { json } from '../../dist/src/math.js';

const [cmd, engine, ...args] = process.argv.slice(2);
const usage = `solana-ops.sh COMMAND ENGINE [arguments]
  create-markets YES_KEYPAIR NO_KEYPAIR      governance creates and registers both books, retry with the same files
  rules SOURCE_ID_HEX DEPTH_LOTS SPREAD_WAD  print immutable OpenBook source-rules hash before listing
  publish [rounds] [interval-ms]            publisher signs the finalized YES book, 0 rounds runs continuously
  arb split-sell|buy-merge CLAIMS           execute an entire profitable complete-set trade atomically
  spot-quotes FAIR_TICK HALF_TICKS LOTS     replace post-only YES and NO quotes on a dedicated maker wallet
  cancel-spot                              cancel both books and settle free balances
  split|merge ATOMS / redeem YES_ATOMS NO_ATOMS / sync
  crank                                    consume pending fills and out events on both registered books
  quotes                                   re-quote the perp around its guarded INDEX
  breaker                                  report restriction, clear only with SOLANA_MONITOR_KEYPAIR
  keeper [rounds] [interval-ms]             crank, roll, activate, liquidate, check breaker, quote and sample
SOLANA_NATIVE_MANIFEST is a JSON file with genesisHash and markets[{marketId,engine,vault,registration}].
marketId is 64 lower-case hex digits. Other keys are base58. SOLANA_NATIVE_RPC defaults to loopback.
SOLANA_KEYPAIR is the fee payer, governance for create-markets, trader for arb or spot-quotes.
SOLANA_PUBLISHER_KEYPAIR and SOLANA_MAKER_KEYPAIR select the respective signing roles.
Store keypair files outside the repository. All writes require a local-validator endpoint.`;
if (!cmd || cmd === '--help' || cmd === 'help') { console.log(usage); process.exit(0); }
if (!engine) throw new Error(usage);
const counts = new Map<string, [number, number]>([
  ['create-markets',[2,2]], ['rules',[3,3]], ['publish',[0,2]], ['arb',[2,2]], ['spot-quotes',[3,3]], ['cancel-spot',[0,0]],
  ['split',[1,1]], ['merge',[1,1]], ['redeem',[2,2]], ['sync',[0,0]], ['crank',[0,0]], ['quotes',[0,0]], ['breaker',[0,0]], ['keeper',[0,2]]
]);
const range = counts.get(cmd);
if (!range || args.length < range[0] || args.length > range[1]) throw new Error(usage);
const uint = (s: string | undefined) => {
  if (s === undefined || !/^(0|[1-9]\d*)$/.test(s)) throw new Error('Unsigned decimal argument required');
  return BigInt(s);
};
const root = resolve(import.meta.dirname, '../../../..');
const c = await DexChain.connect(engine, cmd !== 'rules', root);
if (cmd === 'rules') {
  if (!/^[a-f0-9]{64}$/.test(args[0]!)) throw new Error('Source ID must be 32 bytes of lowercase hex');
  console.log(await listingRules(c, Buffer.from(args[0]!, 'hex'), uint(args[1]), uint(args[2])));
} else {
  const payer = readKeypair(process.env.SOLANA_KEYPAIR);
  const desk = new SpotDesk(c, payer);
  const monitor = process.env.SOLANA_MONITOR_KEYPAIR ? readKeypair(process.env.SOLANA_MONITOR_KEYPAIR) : undefined;
  let output: unknown;
  switch (cmd) {
    case 'create-markets': output = await desk.createMarkets(readKeypair(args[0]), readKeypair(args[1])); break;
    case 'arb':
      if (args[0] !== 'split-sell' && args[0] !== 'buy-merge') throw new Error(usage);
      output = await desk.arbitrage(args[0], uint(args[1])); break;
    case 'spot-quotes': output = await desk.quoteSpot(uint(args[0]), uint(args[1]), uint(args[2]), false); break;
    case 'cancel-spot': output = await desk.quoteSpot(0n, 0n, 0n, true); break;
    case 'split': case 'merge': case 'redeem': {
      const { collateral } = await c.vaultState();
      await desk.ensureTokenAccounts(collateral);
      output = await c.send(payer, [c.setIx(cmd, payer.publicKey, collateral, uint(args[0]), cmd === 'redeem' ? uint(args[1]) : undefined)]);
      break;
    }
    case 'sync': output = await c.send(payer, [c.ix('native', 'sync_resolution', { market: c.engine })]); break;
    case 'crank': output = await desk.crank(); break;
    case 'breaker': output = await breaker(c, payer, monitor); break;
    case 'quotes': output = await quotes(c, readKeypair(process.env.SOLANA_MAKER_KEYPAIR), true); break;
    case 'publish': case 'keeper': {
      const rounds = uint(args[0] ?? '1'), interval = uint(args[1] ?? (cmd === 'publish' ? '5000' : '90000'));
      if (interval < 1n || interval > 2147483647n) throw new Error('Interval must fit the Node timer');
      const signer = cmd === 'publish' ? readKeypair(process.env.SOLANA_PUBLISHER_KEYPAIR) : undefined;
      const keeper = cmd === 'keeper' ? new NativeKeeper(c, payer, readKeypair(process.env.SOLANA_MAKER_KEYPAIR), monitor) : undefined;
      let failures = 0;
      for (let i = 0n; !rounds || i < rounds; i++) {
        try {
          const result = keeper ? await keeper.pass(() => desk.crank()) :
            await publish(c, signer!, payer, envUint('MINIMUM_HEADROOM_MS', '5000'));
          console.log(json(result)); failures = 0;
          if ('marketClosed' in result && result.marketClosed) break;
        } catch (e) {
          const message = e instanceof Error ? e.message : String(e);
          if (/IDENTITY|QUARANTINED|BALANCE_TOO_LOW/.test(message) || ++failures >= 5 || (rounds && i + 1n === rounds)) throw e;
          console.error(json({ withheld: message }));
        }
        if (!rounds || i + 1n < rounds) await sleep(Number(interval));
      }
      break;
    }
  }
  if (output !== undefined) console.log(json(output));
}
