// What the supervisor does when a worker exits: restart it (with backoff) or block it for operator review.
// A child that ran this long without failing starts a fresh restart budget.
export const STABLE_RUN_MS = 600_000;

export function exitPolicy({ code, signal, text = '', restarts = 0 }) {
  const lines = text.split('\n').map(line => line.trim()).filter(Boolean);
  let failure = lines.at(-1) ?? '';
  for (const line of [...lines].reverse()) {
    const error = line.match(/^(?:\w*Error):\s*(.+)/);
    if (error) { failure = error[1]; break; }
    try {
      const row = JSON.parse(line);
      const reason = row.stoppedFor ?? row.error ?? (row.stopped || row.fatal ? row.reason : undefined);
      if (typeof reason === 'string') { failure = reason; break; }
    } catch { /* Ordinary worker/stack output is not a structured failure. */ }
  }
  // A lapsed journal lease (host sleep, long pause) fences the old writer. The supervisor lock
  // guarantees one writer; a restarted worker re-acquires the lease and reconciles its journal
  // before it signs anything, so a backed-off restart is safe.
  if (/\b(?:[A-Z]+_)?WRITER_FENCED\b/.test(failure)) {
    if (restarts >= 5) return { action: 'block', reason: 'restart-limit' };
    return { action: 'restart', delayMs: Math.min(60_000, 5_000 * 2 ** restarts), reason: 'writer-fenced' };
  }
  // Out of memory aborts the worker mid-loop; journals are durable and reconciled before any new
  // signature, so a backed-off restart is safe (the restart budget still applies).
  if (/JavaScript heap out of memory|Allocation failed - JavaScript heap/.test(text.slice(-65_536))) {
    if (restarts >= 5) return { action: 'block', reason: 'restart-limit' };
    return { action: 'restart', delayMs: Math.min(60_000, 5_000 * 2 ** restarts), reason: 'out-of-memory' };
  }
  // Match error codes/phrases, not healthy JSON fields such as "budget".
  const fatalCode = /\b(?:[A-Z0-9]+_)*(?:NONCE|INTEGRITY|MISMATCH|NONCANONICAL|QUARANTINED|LOCKED|RETIRED|RECONCILIATION)(?:_[A-Z0-9]+)*\b/;
  if (code === 78 || fatalCode.test(failure) || /cost.limit.exceeded|insufficient.funds|WRONG_CHAIN|EEXIST/i.test(failure))
    return { action: 'block', reason: 'operator-review-required' };
  if (restarts >= 5) return { action: 'block', reason: 'restart-limit' };
  // The RPC provider failed a read ("Internal error"): the node, not the call. Retry with backoff.
  if (code !== 0 && !signal && /^RPC Request failed\.?$/.test(failure) && /details: "Internal error"/.test(text.slice(-4096)))
    return { action: 'restart', delayMs: Math.min(60_000, 2_000 * 2 ** restarts), reason: 'transient-read-failure' };
  if (code !== 0 && !signal && /timeout|timed.out|ECONNRESET|ECONNREFUSED|ENOTFOUND|EAI_AGAIN|HTTP_429|HTTP_5\d\d|rate.limit|fetch.failed|READ_FAILED|RPC_UNAVAILABLE|RPC_POOL_(?:UNAVAILABLE|BUSY|BLOCK_CHANGED)/i.test(failure))
    return { action: 'restart', delayMs: Math.min(60_000, 2_000 * 2 ** restarts), reason: 'transient-read-failure' };
  return { action: 'block', reason: 'unexpected-worker-exit' };
}

/** Worker output with role secrets and provider URLs removed. */
export function redact(text, secrets = []) {
  let value = String(text);
  for (const secret of secrets.filter(s => typeof s === 'string' && s.length > 8).sort((a,b) => b.length-a.length)) value = value.split(secret).join('[redacted]');
  return value.replace(/https?:\/\/[^\s"'<>]+/g, '[rpc-url]').replace(/(?:private[_ -]?key|authorization|api[_ -]?key)\s*[:=]\s*\S+/ig, '[credential-redacted]');
}
