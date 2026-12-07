import { errorIdentities } from './error-identities.js';
import {
  isSolanaError, SOLANA_ERROR__INSTRUCTION_ERROR__CUSTOM,
  SOLANA_ERROR__JSON_RPC__SERVER_ERROR_SEND_TRANSACTION_PREFLIGHT_FAILURE,
} from '@solana/kit';

export type SolanaErrorIdentity = {
  programAddress: string;
  code: number;
  name: string;
  message: string;
};

export function getSolanaErrorIdentity(programAddress: string, code: number): SolanaErrorIdentity | undefined {
  const identity = errorIdentities[programAddress]?.[code];
  return identity && { programAddress, code, ...identity };
}

function describe(value: unknown): string {
  if (value instanceof Error) return value.message;
  if (typeof value === 'string') return value;
  return JSON.stringify(value, (_key, item) => typeof item === 'bigint' ? item.toString() : item) ?? String(value);
}

function safeUnsigned(value: unknown): number | undefined {
  if (typeof value === 'bigint') return value >= 0n && value <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(value) : undefined;
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : undefined;
}

/** A transaction failure's program is part of its identity: Anchor code 6001
 * means different things in the engine, oracle and native programs.
 */
export class SolanaTransactionError extends Error {
  readonly chain = 'solana';
  readonly programAddress?: string;
  readonly code?: number;
  readonly identity?: SolanaErrorIdentity;
  readonly instructionIndex?: number;
  readonly logs: readonly string[];
  readonly signature?: string;

  constructor(input: {
    error: unknown;
    logs?: readonly string[];
    programAddresses?: readonly string[];
    signature?: string;
  }) {
    let rawError = input.error;
    let logs = input.logs;
    let description = input.error;
    // Kit normalizes JSON-RPC preflight errors: logs stay in the outer context,
    // while the decoded instruction failure becomes its cause.
    if (isSolanaError(input.error, SOLANA_ERROR__JSON_RPC__SERVER_ERROR_SEND_TRANSACTION_PREFLIGHT_FAILURE)) {
      logs ??= input.error.context.logs ?? [];
      description = input.error.cause ?? input.error;
      if (isSolanaError(input.error.cause, SOLANA_ERROR__INSTRUCTION_ERROR__CUSTOM)) {
        rawError = { InstructionError: [input.error.cause.context.index, { Custom: input.error.cause.context.code }] };
      }
    }
    const error = rawError as { InstructionError?: unknown } | null;
    const instructionError = error && typeof error === 'object' ? error.InstructionError : undefined;
    const [index, failure] = Array.isArray(instructionError) ? instructionError : [];
    const instructionIndex = safeUnsigned(index);
    const custom = failure && typeof failure === 'object' ? (failure as { Custom?: unknown }).Custom : undefined;
    const code = safeUnsigned(custom);
    const instructionProgram = instructionIndex === undefined ? undefined : input.programAddresses?.[instructionIndex];
    let programAddress: string | undefined;
    // The first failed CPI is the source of a propagated custom error. Only
    // accept a runtime failure line for a program on the actual invoke stack;
    // user-emitted "Program log:" text never provides identity.
    const stack: string[] = [];
    for (const line of logs ?? []) {
      const invoke = /^Program ([1-9A-HJ-NP-Za-km-z]+) invoke \[([0-9]+)\]$/.exec(line);
      if (invoke) { stack.length = Number(invoke[2]) - 1; stack.push(invoke[1]); continue; }
      const failed = /^Program ([1-9A-HJ-NP-Za-km-z]+) failed: custom program error: 0x([0-9a-fA-F]+)$/.exec(line);
      if (failed && stack.at(-1) === failed[1] && (instructionProgram === undefined || stack[0] === instructionProgram)
        && code !== undefined && Number.parseInt(failed[2], 16) === code) {
        programAddress = failed[1];
        break;
      }
      const success = /^Program ([1-9A-HJ-NP-Za-km-z]+) success$/.exec(line);
      if (success && stack.at(-1) === success[1]) stack.pop();
    }
    const identity = programAddress !== undefined && code !== undefined ? getSolanaErrorIdentity(programAddress, code) : undefined;
    super(identity ? `${identity.name}: ${identity.message}` : `Solana transaction failed: ${describe(description)}`, { cause: input.error });
    this.name = 'SolanaTransactionError';
    this.programAddress = programAddress;
    this.code = code;
    this.identity = identity;
    this.instructionIndex = instructionIndex;
    this.logs = logs ?? [];
    this.signature = input.signature;
  }
}
