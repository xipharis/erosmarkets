import { fileURLToPath } from 'node:url'

/** The oracle workspace root (oracle/), where the shared test vectors live (vectors/). */
export const ORACLE_ROOT = fileURLToPath(new URL('../../../', import.meta.url))
