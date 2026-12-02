// Callers supply independently reviewed deployment/build pins. The candidate
// manifest is never its own source of trust.
export { verifySolanaManifest as ensureSolanaDeployment } from "@eros/solana-clients/manifest";
