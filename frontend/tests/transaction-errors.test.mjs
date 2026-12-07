import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { revertMessage } from '../src/lib/transaction-errors.ts';
import { EROS_ENGINE_PROGRAM_ADDRESS } from '@eros/solana-clients/engine';
import { EROS_NATIVE_PROGRAM_ADDRESS } from '@eros/solana-clients/native';

// tsx loads this package's .ts modules through CommonJS. Use the same viem
// constructor instances here so instanceof exercises the application's path.
const { BaseError, ContractFunctionRevertedError, UserRejectedRequestError, encodeErrorResult, parseAbi } = createRequire(import.meta.url)('viem');
const { SolanaTransactionError } = createRequire(import.meta.url)('@eros/solana-clients/errors');

const vaultErrors = parseAbi(['error Unauthorized()', 'error BadUnits()', 'error Reentrant()', 'error TransferFailed()']);
const engineErrors = parseAbi(['error BadState()', 'error Coverage()', 'error Rejected()', 'error Stale()']);
const nested = error => new BaseError('Transaction could not be prepared', {
  cause: new BaseError('Contract call failed', { cause: error }),
});
const reverted = (data, abi = vaultErrors, functionName = 'allocate') =>
  new ContractFunctionRevertedError({ abi, data, functionName });

test('the verified BadState selector is decoded when bubbled through a vault call', () => {
  assert.equal(encodeErrorResult({ abi: engineErrors, errorName: 'BadState' }), '0x8523b62a');
  const error = reverted('0x8523b62a');
  assert.equal(error.data, undefined, 'the vault ABI cannot decode the engine error');
  assert.match(error.shortMessage, /0x8523b62a/);
  const message = revertMessage(nested(error), { functionName: 'allocate' });
  assert.match(message, /cannot accept collateral in its current state/);
  assert.match(message, /maintenance may be required/);
  assert.doesNotMatch(message, /0x|rollover|funds (?:lost|safe)/i);
});

test('decoded BadState uses the same explanation without asserting a specific maintenance cause', () => {
  const error = reverted('0x8523b62a', engineErrors, 'placeOrder');
  assert.equal(error.data.errorName, 'BadState');
  const message = revertMessage(nested(error));
  assert.match(message, /cannot process this action in its current state/);
  assert.match(message, /maintenance may be required/);
  assert.doesNotMatch(message, /accept collateral|rollover|0x/i);
});

test('verified vault and engine errors receive messages whether originally decoded or bubbled', () => {
  for (const [errorName, abi, expected] of [
    ['TransferFailed', vaultErrors, /collateral transfer failed/],
    ['Unauthorized', vaultErrors, /selected wallet and the market status/],
    ['BadUnits', vaultErrors, /amount or input values/],
    ['Reentrant', vaultErrors, /transaction safety check/],
    ['Coverage', engineErrors, /reserve coverage/],
    ['Rejected', engineErrors, /risk checks did not approve/],
    ['Stale', engineErrors, /state changed or is no longer current/],
  ]) {
    const data = encodeErrorResult({ abi, errorName });
    for (const suppliedAbi of [abi, []]) {
      assert.match(revertMessage(nested(reverted(data, suppliedAbi))), expected);
    }
  }
});

test('unknown and malformed selectors keep the original viem fallback', () => {
  for (const raw of ['0xdeadbeef', '0x8523b62b', '0x85', '0x']) {
    const error = reverted(raw);
    assert.equal(revertMessage(nested(error), { functionName: 'allocate' }), error.shortMessage);
  }
  const unknownAbi = parseAbi(['error FutureContractError(uint256 value)']);
  const error = reverted(encodeErrorResult({ abi: unknownAbi, errorName: 'FutureContractError', args: [7n] }), unknownAbi);
  assert.equal(revertMessage(nested(error)), 'Reverted: FutureContractError');
});

test('network failures, wallet rejection, ordinary errors and text retain their original messages', () => {
  const network = new BaseError('Unable to reach the RPC server');
  const rejection = new UserRejectedRequestError(new Error('User declined'));
  assert.equal(revertMessage(network), network.shortMessage);
  assert.equal(revertMessage(rejection), rejection.shortMessage);
  assert.equal(revertMessage(new Error('Wallet disconnected')), 'Wallet disconnected');
  assert.equal(revertMessage('No transaction was sent'), 'No transaction was sent');
  assert.equal(revertMessage(new BaseError('RPC reply mentioned 0x8523b62a')), 'RPC reply mentioned 0x8523b62a');
});

test('a crossing Post only order gets a plain explanation, decoded or raw', () => {
  const book = parseAbi(['error PostOnlyCrosses()']);
  const raw = encodeErrorResult({ abi: book, errorName: 'PostOnlyCrosses' });
  for (const error of [reverted(raw, book, 'placeOrder'), reverted(raw, vaultErrors, 'placeOrder')]) {
    const message = revertMessage(nested(error));
    assert.match(message, /Post only order must rest in the book/);
    assert.match(message, /Choose Limit or IOC/);
  }
});

test('Solana engine errors map to the EVM message for the same name, by IDL identity', () => {
  const idl = JSON.parse(readFileSync(new URL('../../solana/idl/eros_engine.json', import.meta.url), 'utf8'));
  assert.equal(idl.address, EROS_ENGINE_PROGRAM_ADDRESS);
  const code = name => idl.errors.find(error => error.name === name).code;
  const failure = (program, code) => new SolanaTransactionError({
    error: { InstructionError: [0, { Custom: code }] }, programAddresses: [program],
    logs: [`Program ${program} invoke [1]`, `Program ${program} failed: custom program error: 0x${code.toString(16)}`],
  });
  const evmAbi = parseAbi(['error BadState()', 'error Unauthorized()', 'error BadUnits()', 'error Coverage()',
    'error Rejected()', 'error Stale()', 'error TransferFailed()', 'error PostOnlyCrosses()']);
  // Every name knownMessage maps. Reentrant is EVM-only: the engine IDL has no
  // such error (the Solana runtime rejects cross-program reentrancy).
  assert.equal(idl.errors.some(error => error.name === 'Reentrant'), false);
  for (const [name, context] of [['BadState', { functionName: 'allocate' }], ['BadState', undefined], ['Unauthorized'],
    ['BadUnits'], ['Coverage'], ['Rejected'], ['Stale'], ['TransferFailed'], ['PostOnlyCrosses']]) {
    const evm = revertMessage(nested(reverted(encodeErrorResult({ abi: evmAbi, errorName: name }), evmAbi)), context);
    const solana = failure(EROS_ENGINE_PROGRAM_ADDRESS, code(name));
    assert.notEqual(evm, solana.message, name);
    assert.equal(revertMessage(solana, context), evm, name);
  }
  const unauthorized = failure(EROS_ENGINE_PROGRAM_ADDRESS, code('Unauthorized'));
  for (const error of [failure(EROS_NATIVE_PROGRAM_ADDRESS, 6000), failure(EROS_ENGINE_PROGRAM_ADDRESS, 9999),
    new SolanaTransactionError({ error: { InstructionError: [0, 'ComputationalBudgetExceeded'] } }),
    new SolanaTransactionError({ error: { InstructionError: [0, { Custom: 6000 }] } })]) {
    assert.equal(revertMessage(error), error.message);
    assert.notEqual(revertMessage(error), revertMessage(unauthorized));
  }
});
