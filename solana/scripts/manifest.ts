// Build @eros/solana-clients first; this entrypoint runs with pinned Node 24.
import { fileURLToPath } from 'node:url';
import { runManifestCli } from '../clients/dist/manifest/cli.js';

await runManifestCli(process.argv.slice(2), fileURLToPath(new URL('../', import.meta.url)));
