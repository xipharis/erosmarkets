// CP12 resolution actions on Solana (`lib/solana/oracle-actions.ts`).
// Expected values: the venue assertion id comes from eros-venue's own `assertion_id` (emitted by the Rust layouts test
// into solana/clients/layouts.json); the account rules come from the program: assertions.rs `assert` makes the venue
// assertion for `keccak(market ‖ payer ‖ attempts)`, where the payer is the treasury for assertProposal and the
// proposer's own wallet for proposePermissionless (bonded from that wallet's associated token account).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { address, getProgramDerivedAddress } from '@solana/kit';
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import * as oracle from '@eros/solana-clients/oracle';
import layouts from '../../solana/clients/layouts.json' with { type: 'json' };
import manifest from '../src/config/public-manifest.solana.json' with { type: 'json' };
import { assertionIdFor, oracleActionInstruction, proposeInstruction } from '../src/lib/solana/oracle-actions.ts';

const v = layouts.venueAssertionId;
const hex = (b) => Buffer.from(b).toString('hex');
const program = address(manifest.programs.oracle.address), venueProgram = address(manifest.programs.venue.address);
const market = manifest.markets[0], marketId = Uint8Array.from(Buffer.from(market.marketId, 'hex'));
const pda = async (prog, ...seeds) => (await getProgramDerivedAddress({ programAddress: prog, seeds })).at(0);
const WALLET = await pda(program, 'test-wallet');
const WATCHDOG = await pda(program, 'test-watchdog');

test('the assertion id equals eros-venue assertion_id for the same market, payer and nonce', () => {
  assert.equal(hex(assertionIdFor(Uint8Array.from(Buffer.from(v.marketIdHex, 'hex')), v.payer, v.nonce)), v.idHex);
  assert.notEqual(hex(assertionIdFor(Uint8Array.from(Buffer.from(v.marketIdHex, 'hex')), v.payer, v.nonce + 1)), v.idHex, 'the nonce is part of the id');
});

const snapshot = async (attempts, venue = venueProgram) => ({ solana: {
  marketId, program, venueProgram, market,
  config: { usdc: address(manifest.mints.collateral.address) },
  core: { groupExclusive: false, groupId: new Uint8Array(32), uma: { bondCurrency: address(manifest.mints.collateral.address) } },
  coreAddress: address(market.marketCore), resolutionAddress: address(market.resolution),
  resolution: { attempts, assertionId: new Uint8Array(32), proposer: '11111111111111111111111111111111' },
  trustSet: { cfg: { venue } }, trustSetAddress: await pda(program, 'trust_set-test'), watchdogAddress: WATCHDOG,
  globalsAddress: await pda(program, 'globals-test'), textAddress: await pda(program, 'text-test'),
} });

test('proposePermissionless: bonds from the proposer wallet and targets the venue assertion for (market, wallet, attempts)', async () => {
  const ix = await proposeInstruction(await snapshot(1), WALLET, 1, 'https://e.example/x', new Uint8Array(32).fill(9));
  assert.equal(ix.programAddress, program);
  const [ata] = await findAssociatedTokenPda({ mint: address(manifest.mints.collateral.address), owner: WALLET, tokenProgram: TOKEN_PROGRAM_ADDRESS });
  const keys = ix.accounts.map((a) => a.address);
  assert.ok(keys.includes(ata), 'bond token is the wallet ATA of the bond mint');
  assert.ok(keys.includes(await pda(venueProgram, 'assertion', assertionIdFor(marketId, WALLET, 1))), 'venue assertion for nonce 1');
  assert.ok(!keys.includes(await pda(venueProgram, 'assertion', assertionIdFor(marketId, WALLET, 0))), 'not for another nonce');
  const signer = ix.accounts.find((a) => a.address === WALLET);
  assert.ok(signer && signer.role >= 2, 'the wallet signs');
});

test('assertProposal: the treasury pays, so the venue assertion is for (market, treasury, attempts)', async () => {
  const ix = await oracleActionInstruction(await snapshot(2), 'assertProposal', WALLET, async () => { throw new Error('no read needed'); });
  const [treasury] = await oracle.findTreasuryPda();
  const keys = ix.accounts.map((a) => a.address);
  assert.ok(keys.includes(await pda(venueProgram, 'assertion', assertionIdFor(marketId, treasury, 2))));
  assert.ok(keys.includes(await pda(program, 'treasury', 'token')), 'bond from the treasury token account');
});

test('refuses a trust set that names another venue', async () => {
  await assert.rejects(proposeInstruction(await snapshot(0, WATCHDOG), WALLET, 1, 'https://e.example/x', new Uint8Array(32).fill(9)), /another venue/);
});
