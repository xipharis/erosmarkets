import { readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import {
  appendTransactionMessageInstructions, createKeyPairSignerFromBytes, createSolanaRpc, createTransactionMessage,
  getBase64EncodedWireTransaction, pipe, setTransactionMessageFeePayerSigner, setTransactionMessageLifetimeUsingBlockhash,
  signTransactionMessageWithSigners, getSignatureFromTransaction, type Instruction,
} from "@solana/kit";
import { createSolanaFaucet, type DevnetUsdc } from "@/server/solana-faucet";
import { solanaManifest } from "@/config/solana";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

const DEVNET_GENESIS = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";

/** Devnet test USDC (CP14): only with SOLANA_DEVNET_FAUCET_KEYPAIR, a fee-payer key file outside this repository,
 *  and an upstream RPC whose genesis is devnet and the manifest's. Never for any other cluster. */
async function devnetUsdc(upstreamUrl: string | undefined): Promise<DevnetUsdc | undefined> {
  // Hosted builds (Vercel) have no key files: SOLANA_DEVNET_FAUCET_KEYPAIR_JSON holds the same JSON byte array.
  const manifest = solanaManifest(), file = process.env.SOLANA_DEVNET_FAUCET_KEYPAIR, inline = process.env.SOLANA_DEVNET_FAUCET_KEYPAIR_JSON;
  if (manifest.cluster !== "devnet" || !(file || inline) || !upstreamUrl) return undefined;
  let bytes: string;
  if (inline) bytes = inline;
  else {
    const real = realpathSync(file!), repo = realpathSync(join(process.cwd(), ".."));
    if (real.startsWith(repo + "/")) throw new Error("SOLANA_DEVNET_FAUCET_KEYPAIR must be outside the repository");
    bytes = readFileSync(real, "utf8");
  }
  const payer = await createKeyPairSignerFromBytes(Uint8Array.from(JSON.parse(bytes) as number[]));
  const rpc = createSolanaRpc(upstreamUrl);
  const genesis = await rpc.getGenesisHash().send();
  if (genesis !== DEVNET_GENESIS || genesis !== manifest.genesisHash) throw new Error("Faucet RPC is not the manifest's devnet");
  const send = async (built: Instruction[]) => {
    // The handler fills the payer slot with a placeholder signer; the payer key signs here (same address, role kept).
    const instructions = built.map((ix) => ({ ...ix, accounts: ix.accounts?.map((a) => ({ address: a.address, role: a.role })) }));
    const { value: blockhash } = await rpc.getLatestBlockhash({ commitment: "confirmed" }).send();
    const tx = await signTransactionMessageWithSigners(pipe(createTransactionMessage({ version: 0 }),
      (m) => setTransactionMessageFeePayerSigner(payer, m), (m) => setTransactionMessageLifetimeUsingBlockhash(blockhash, m),
      (m) => appendTransactionMessageInstructions(instructions, m)));
    const signature = getSignatureFromTransaction(tx);
    await rpc.sendTransaction(getBase64EncodedWireTransaction(tx), { encoding: "base64", preflightCommitment: "confirmed" }).send();
    for (let i = 0; i < 60; i++) {   // confirm (about 30 s), so the balance shows when the button reports success
      const { value: [status] } = await rpc.getSignatureStatuses([signature]).send();
      if (status?.err) throw new Error("faucet transaction failed");
      if (status?.confirmationStatus === "confirmed" || status?.confirmationStatus === "finalized") return signature;
      await new Promise((r) => setTimeout(r, 500));
    }
    throw new Error("faucet transaction not confirmed");
  };
  return { oracleProgram: manifest.programs.oracle.address, mint: manifest.mints.collateral.address,
    decimals: manifest.mints.collateral.decimals, payer: payer.address, send, maxPerHour: 120 };
}

let handler: Promise<(request: Request) => Promise<Response>> | undefined;
export async function POST(request: Request) {
  handler ??= (async () => {
    const upstreamUrl = process.env.SOLANA_RPC_URL;
    return createSolanaFaucet({ cluster: solanaManifest().cluster, upstreamUrl, controlUrl: process.env.SOLANA_DEV_CONTROL_URL,
      devnetUsdc: await devnetUsdc(upstreamUrl) });
  })().catch((e) => { handler = undefined; throw e; });
  return (await handler)(request);
}
