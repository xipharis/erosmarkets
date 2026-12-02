// Independent SD-08 encoder and Ed25519 signer. Only public keys/signatures are written.
// Node's built-in TypeScript support is sufficient; no SDK encoder or Rust output is used.
import { createHash, createPrivateKey, createPublicKey, sign } from "node:crypto";
import { readFileSync, mkdirSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const output = resolve(root, "programs/eros-oracle/vectors/signatures.json");
const sha = (...parts: Uint8Array[]) => createHash("sha256").update(Buffer.concat(parts)).digest();
const u16 = (n: number) => { const b = Buffer.alloc(2); b.writeUInt16LE(n); return b; };
const u32 = (n: number) => { const b = Buffer.alloc(4); b.writeUInt32LE(n); return b; };
const u64 = (n: bigint) => { const b = Buffer.alloc(8); b.writeBigUInt64LE(n); return b; };
const bytes = (n: number) => Buffer.alloc(32, n);
function decode58(s: string): Buffer {
  const alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
  let n = 0n;
  for (const c of s) {
    const d = alphabet.indexOf(c);
    if (d < 0) throw new Error("invalid base58");
    n = n * 58n + BigInt(d);
  }
  const out = Buffer.from(n.toString(16).padStart(64, "0"), "hex");
  if (out.length !== 32) throw new Error("program id is not 32 bytes");
  return out;
}
const id = readFileSync(resolve(root, "Anchor.toml"), "utf8").match(/^eros_oracle = "([^"]+)"/m)?.[1];
if (!id) throw new Error("missing configured oracle program id");
const program = decode58(id);
const cluster = bytes(42);
const payloads = {
  panel: Buffer.concat([
    bytes(1), Buffer.from([2, 1, 1, 2, 4]),
    u16(9500), u16(9999), u16(10000), bytes(8), bytes(9), bytes(6),
    Buffer.from([1]), u32(7), u64(1_800_001_000n),
  ]),
  reviewed: Buffer.concat([
    bytes(2), Buffer.from([2]), bytes(8), bytes(9), bytes(10),
    Buffer.from([2, 2, 1]), u32(7), u64(1_800_001_000n),
  ]),
};
const vectors = Object.entries(payloads).map(([purpose, payload]) => {
  const domain = sha(Buffer.from("eros:"), Buffer.from(purpose), program, cluster, u32(1));
  const message = sha(domain, payload);
  // Deterministic, publicly reproducible test-only material; never a deployment/wallet key.
  const seed = sha(Buffer.from(`eros-cp07-signature-fixture:${purpose}`));
  const key = createPrivateKey({
    key: Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), seed]),
    format: "der", type: "pkcs8",
  });
  const publicKey = createPublicKey(key).export({ format: "der", type: "spki" }).subarray(-32);
  return Object.fromEntries(Object.entries({
    purpose, program, cluster, payload, domain, message, public_key: publicKey,
    signature: sign(null, message, key),
  }).map(([k, v]) => [k, typeof v === "string" ? v : v.toString("hex")]));
});
const json = JSON.stringify({ version: 1, vectors }, null, 2) + "\n";
if (process.argv.includes("--check")) {
  if (readFileSync(output, "utf8") !== json) throw new Error("oracle signature vectors are stale");
  console.log("oracle signature vectors current");
} else {
  mkdirSync(dirname(output), { recursive: true });
  writeFileSync(output, json);
  console.log(output);
}
