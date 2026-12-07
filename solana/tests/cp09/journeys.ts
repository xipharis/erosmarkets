import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const root = fileURLToPath(new URL('../../../', import.meta.url));
export type TradeJourney = {
  depositedAtoms: bigint; allocatedAtoms: bigint;
  order: { lots: bigint; tick: number; isBid: boolean };
  orderPresentAfterCancel: boolean; freeAtomsAfterRelease: bigint; freeAtomsAfterWithdraw: bigint;
  initialTokenAtoms: bigint; finalTokenAtoms: bigint; confirmedTransactions: number;
  decodedEvents: number; subscriptionEvents: number; eventsAfterUnsubscribe: number; returnDataChecked?: boolean;
  computeUnits?: bigint[];
};

export async function runSolanaTradeJourney(): Promise<TradeJourney> {
  const { stdout } = await promisify(execFile)('cargo', ['+1.96.0', 'test', '--manifest-path', 'solana/Cargo.toml',
    '-p', 'eros-oracle-tests', '--test', 'cp09', '--', '--ignored', '--exact', 'cp09_real_validator_workflows', '--nocapture'], {
    cwd: root, env: { ...process.env, EROS_NATIVE_VALIDATOR: '1', CARGO_PROFILE_DEV_DEBUG: '0' },
    maxBuffer: 20 * 1024 * 1024, timeout: 600_000,
  });
  await mkdir(root + 'artifacts/port/CP09', { recursive: true });
  await writeFile(root + 'artifacts/port/CP09/solana-workflow.log', stdout);
  const line = stdout.split('\n').find(line => line.startsWith('CP09_RESULT:'));
  assert.ok(line, 'real-validator runner returned its public results');
  return JSON.parse(line.slice('CP09_RESULT:'.length), (_key, value) =>
    typeof value === 'string' && /^\d+$/.test(value) ? BigInt(value) : value) as TradeJourney;
}
