// CP12: the Solana build's `@/lib/public-client`. Shared modules still import the EVM viem client; on Solana every
// EVM read fails loudly and by name, so a screen that has not been ported shows a read error instead of crashing
// at import or showing invented values. Ported reads use `lib/solana/*`.
const fail = (method: string) => () => { throw new Error(`EVM read not available on Solana: ${method}`); };
export const client = new Proxy({} as Record<string, unknown>, {
  get: (_target, key) => (key === "then" ? undefined : fail(String(key))),
}) as never;
