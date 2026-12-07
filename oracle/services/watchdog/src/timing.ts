export const DISPUTE_MARGIN_SECS = 600n
export type Liveness = { livenessL1: bigint; livenessAuto: bigint; livenessReviewed: bigint }

export function assertLiveness(liveness: Liveness, margin: bigint): void {
  for (const [path, seconds] of Object.entries(liveness)) {
    if (seconds <= margin) throw new Error(`WATCHDOG_LIVENESS_INCOMPATIBLE: ${path}=${seconds}s must exceed dispute margin ${margin}s`)
  }
}
