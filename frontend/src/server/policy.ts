import { engineAbi } from "@/abi/engine";
import { markets } from "@/config/deployment";
import type { PolicyCreateParams } from "@privy-io/node/resources";
import engineIdl from "../../../solana/idl/eros_engine.json";
import { parseSolanaManifest, type SolanaManifest } from "@eros/solana-clients/manifest";
import { COMPUTE_BUDGET_PROGRAM_ADDRESS, MAX_COMPUTE_UNIT_LIMIT, getSetComputeUnitLimitDiscriminatorBytes,
  getSetComputeUnitPriceDiscriminatorBytes } from "@solana-program/compute-budget";

export type SignerMode = "trade" | "protect";
export const delegatedEngines = markets.map((m) => m.engine.toLowerCase());
export function expectedPolicy(mode: SignerMode): PolicyCreateParams {
  return { version: "1.0", name: `eros-${mode}`, chain_type: "ethereum", rules: ["placeOrder", "cancel", "cancelAll"].map((fn) => ({
    name: `${mode}: ${fn}`, method: "eth_sendTransaction", action: "ALLOW", conditions: [
      { field_source: "ethereum_transaction", field: "chain_id", operator: "eq", value: "10143" },
      { field_source: "ethereum_transaction", field: "value", operator: "eq", value: "0" },
      { field_source: "ethereum_transaction", field: "to", operator: "in", value: delegatedEngines },
      { field_source: "ethereum_calldata", field: "function_name", operator: "eq", value: fn, abi: JSON.parse(JSON.stringify(engineAbi.filter((a) => a.type === "function" && a.name === fn))) },
      ...(mode === "protect" && fn === "placeOrder" ? [{ field_source: "ethereum_calldata" as const, field: "placeOrder.p.reduceOnly", operator: "eq" as const, value: "true", abi: JSON.parse(JSON.stringify(engineAbi.filter((a) => a.type === "function" && a.name === fn))) }] : []),
    ],
  })) };
}
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value && typeof value === "object") return `{${Object.entries(value).sort(([a], [b]) => a.localeCompare(b)).map(([k, v]) => `${k}:${canonical(v)}`).join(",")}}`;
  // Privy returns addresses checksummed; compare them without case.
  if (typeof value === "string" && /^0x[0-9a-fA-F]{40}$/.test(value)) return JSON.stringify(value.toLowerCase());
  return JSON.stringify(value);
}
export function policyMatches(actual: { version: string; chain_type: string; rules: { action: string; method: string; conditions: unknown }[] }, mode: SignerMode) {
  const normalize = (r: typeof actual.rules) => r.map(({ action, method, conditions }) => ({ action, method, conditions }));
  return actual.version === "1.0" && actual.chain_type === "ethereum" && canonical(normalize(actual.rules)) === canonical(normalize(expectedPolicy(mode).rules));
}

// The documented IDL field source is newer than @privy-io/node 0.35.0's types.
// Keep its exact API shape here; do not weaken it to a program-only allowance.
// https://docs.privy.io/controls/policies/example-policies/solana-idls
type IdlInstruction = { name: string; discriminator: number[]; accounts: unknown[]; args: unknown[] };
type PolicyIdl = { instructions: IdlInstruction[]; types?: { name: string; type: unknown }[] };
type SolanaCondition = { field_source: "solana_program_instruction" | "solana_instruction_data";
  field: string; operator: "eq" | "in" | "lte"; value: string | string[]; idl?: PolicyIdl };
type SolanaPolicy = { version: "1.0"; name: string; chain_type: "solana";
  rules: { name: string; method: "signTransaction"; action: "ALLOW"; conditions: SolanaCondition[] }[] };

function policyIdl(name: string): PolicyIdl {
  const instruction = engineIdl.instructions.find(value => value.name === name);
  if (!instruction) throw new Error("Missing canonical engine instruction for Privy policy.");
  const types: PolicyIdl["types"] = [], added = new Set<string>();
  function visit(value: unknown): void {
    if (!value || typeof value !== "object") return;
    const defined = (value as { defined?: { name?: string } }).defined?.name;
    if (defined && !added.has(defined)) {
      const type = engineIdl.types.find(value => value.name === defined);
      if (!type) throw new Error("Missing canonical engine policy argument type.");
      added.add(defined); types!.push(type); visit(type);
    }
    for (const item of Object.values(value)) visit(item);
  }
  visit(instruction.args);
  return structuredClone({ instructions: [instruction], ...(types.length ? { types } : {}) });
}

/** Owner-approved narrow Compute Budget allowance; all other instructions remain restricted. */
export function expectedSolanaPolicy(mode: SignerMode, value: unknown, maxPriorityFeeMicroLamports: string): SolanaPolicy {
  if (typeof maxPriorityFeeMicroLamports !== "string" || !/^\d+$/.test(maxPriorityFeeMicroLamports) || BigInt(maxPriorityFeeMicroLamports) >= 2n ** 64n) {
    throw new Error("An explicit u64 role priority-fee cap is required for the Solana policy.");
  }
  const manifest = parseSolanaManifest(value);
  const policy: SolanaPolicy = { version: "1.0", name: `eros-solana-${mode}`, chain_type: "solana", rules:
    ["place_order", "cancel", "cancel_all"].map(name => {
      const idl = policyIdl(name);
      const condition = (field: string, value: string | string[], operator: "eq" | "in" = "eq"): SolanaCondition =>
        ({ field_source: "solana_instruction_data", field, value, operator, idl });
      return { name: `${mode}: ${name}`, method: "signTransaction", action: "ALLOW", conditions: [
        { field_source: "solana_program_instruction", field: "programId", operator: "eq", value: manifest.programs.engine.address },
        condition("instruction_name", name), condition(`${name}.accounts.core.market`, manifest.markets.map(m => m.engine), "in"),
        ...(mode === "protect" && name === "place_order" ? [condition("place_order.args.args.reduce_only", "true"), condition("place_order.args.args.kind", "1")] : []),
      ] };
    }) };
  const shapes = [
    { name: "set_compute_unit_limit", discriminator: Array.from(getSetComputeUnitLimitDiscriminatorBytes()), field: "units", type: "u32", cap: String(MAX_COMPUTE_UNIT_LIMIT) },
    { name: "set_compute_unit_price", discriminator: Array.from(getSetComputeUnitPriceDiscriminatorBytes()), field: "micro_lamports", type: "u64", cap: BigInt(maxPriorityFeeMicroLamports).toString() },
  ];
  for (const shape of shapes) {
    const idl = { instructions: [{ name: shape.name, discriminator: shape.discriminator, accounts: [], args: [{ name: shape.field, type: shape.type }] }] };
    policy.rules.push({ name: `${mode}: ${shape.name}`, method: "signTransaction", action: "ALLOW", conditions: [
      { field_source: "solana_program_instruction", field: "programId", operator: "eq", value: COMPUTE_BUDGET_PROGRAM_ADDRESS },
      { field_source: "solana_instruction_data", field: "instruction_name", operator: "eq", value: shape.name, idl },
      { field_source: "solana_instruction_data", field: `${shape.name}.args.${shape.field}`, operator: "lte", value: shape.cap, idl },
    ] });
  }
  return policy;
}

export function solanaPolicyMatches(actual: unknown, mode: SignerMode, manifest: SolanaManifest, maxPriorityFeeMicroLamports: string): boolean {
  if (!actual || typeof actual !== "object") return false;
  const policy = actual as SolanaPolicy;
  if (policy.version !== "1.0" || policy.chain_type !== "solana" || !Array.isArray(policy.rules)) return false;
  // Privy stores rules in its own order, and an allow-set has no order: compare the sorted canonical rules, so the
  // same rules in any order match while any added, missing, repeated or changed rule does not.
  const normalized = (rules: SolanaPolicy["rules"]) => rules.map(({ action, method, conditions }) => canonical({ action, method, conditions })).sort();
  return canonical(normalized(policy.rules)) === canonical(normalized(expectedSolanaPolicy(mode, manifest, maxPriorityFeeMicroLamports).rules));
}
