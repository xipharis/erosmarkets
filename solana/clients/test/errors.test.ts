import assert from 'node:assert/strict';
import { test } from 'node:test';
import { getSolanaErrorFromJsonRpcError } from '@solana/kit';
import { EROS_ENGINE_PROGRAM_ADDRESS } from '../dist/engine/index.js';
import { EROS_ORACLE_PROGRAM_ADDRESS } from '../dist/oracle/index.js';
import { EROS_NATIVE_PROGRAM_ADDRESS } from '../dist/native/index.js';
import { getSolanaErrorIdentity, SolanaTransactionError } from '../dist/errors.js';

test('transaction_failures_preserve_program_identity_and_runtime_details', () => {
  for (const [program, code, name] of [
    [EROS_ENGINE_PROGRAM_ADDRESS, 6001, 'InvalidDependency'],
    [EROS_ORACLE_PROGRAM_ADDRESS, 6001, 'ZeroAddress'],
    [EROS_NATIVE_PROGRAM_ADDRESS, 6001, 'AlreadyBound'],
  ] as const) assert.equal(getSolanaErrorIdentity(program, code)?.name, name);
  assert.equal(getSolanaErrorIdentity('11111111111111111111111111111111', 6001), undefined);
  const inner = new SolanaTransactionError({
    error: { InstructionError: [2, { Custom: 6001 }] },
    programAddresses: [EROS_ENGINE_PROGRAM_ADDRESS, EROS_ENGINE_PROGRAM_ADDRESS, EROS_ORACLE_PROGRAM_ADDRESS],
    logs: [
      `Program ${EROS_ORACLE_PROGRAM_ADDRESS} invoke [1]`,
      `Program ${EROS_ENGINE_PROGRAM_ADDRESS} invoke [2]`,
      `Program ${EROS_ENGINE_PROGRAM_ADDRESS} failed: custom program error: 0x1771`,
      `Program ${EROS_ORACLE_PROGRAM_ADDRESS} failed: custom program error: 0x1771`,
    ],
  });
  assert.equal(inner.programAddress, EROS_ENGINE_PROGRAM_ADDRESS);
  assert.equal(inner.identity?.name, 'InvalidDependency');
  assert.equal(inner.instructionIndex, 2);
  const preflight = new SolanaTransactionError({
    error: getSolanaErrorFromJsonRpcError({ code: -32002, message: 'simulation failed', data: {
      err: { InstructionError: [2, { Custom: 6001 }] }, logs: inner.logs,
    } }),
    programAddresses: [EROS_ENGINE_PROGRAM_ADDRESS, EROS_ENGINE_PROGRAM_ADDRESS, EROS_ORACLE_PROGRAM_ADDRESS],
  });
  assert.deepEqual(preflight.identity, inner.identity);
  assert.equal(preflight.instructionIndex, 2);
  for (const [index, code] of [[2, 6001n], [2n, 6001], [2n, 6001n]] as const) {
    const simulated = new SolanaTransactionError({ error: { InstructionError: [index, { Custom: code }] },
      programAddresses: [EROS_ENGINE_PROGRAM_ADDRESS, EROS_ENGINE_PROGRAM_ADDRESS, EROS_ORACLE_PROGRAM_ADDRESS], logs: inner.logs });
    assert.equal(simulated.instructionIndex, 2);
    assert.equal(simulated.identity?.name, 'InvalidDependency');
  }
  for (const logs of [[], [`Program log: Program ${EROS_ENGINE_PROGRAM_ADDRESS} failed: custom program error: 0x1771`]]) {
    const unknownSource = new SolanaTransactionError({ error: { InstructionError: [0, { Custom: 6001 }] },
      programAddresses: [EROS_ORACLE_PROGRAM_ADDRESS], logs });
    // A propagated CPI code does not identify its originating program unless
    // the runtime invocation/failure records establish that identity.
    assert.equal(unknownSource.identity, undefined);
    assert.match(unknownSource.message, /6001/);
  }
  assert.match(new SolanaTransactionError({ error: { InstructionError: [0, 'ComputationalBudgetExceeded'] } }).message,
    /ComputationalBudgetExceeded/);
  assert.match(new SolanaTransactionError({ error: { InstructionError: [0, { Custom: 9999 }] },
    programAddresses: [EROS_ENGINE_PROGRAM_ADDRESS] }).message, /9999/);
});
