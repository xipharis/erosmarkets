import { expect, test } from 'bun:test'
import { awaitSubmission } from '../src/sign/await-submission'

// The relayer's `submit` journey: each call of `submit` resumes the same journal record (no new transaction). It waits for
// finality up to a deadline; an unfinalized record is reported as pending (exit 0, rerun to finish); a failed or expired one
// is an error (exit 1). Times are a fake clock: checks every 5 s up to 120 s.
test('submit_waits_for_finality_reports_pending_and_fails_only_on_a_failed_or_expired_record', async () => {
  const run = async (statuses: { status: string; outcome?: string }[]) => {
    let now = 0, calls = 0
    const result = await awaitSubmission(async () => ({ signature: 's', ...statuses[Math.min(calls++, statuses.length - 1)] }),
      { waitMs: 120_000, everyMs: 5_000, sleep: async (ms: number) => { now += ms }, now: () => now })
    return { ...result, calls, waited: now }
  }
  // Lands after two re-checks: finalized, exit 0, 10 s waited.
  expect(await run([{ status: 'pending' }, { status: 'confirmed' }, { status: 'finalized', outcome: 'succeeded' }]))
    .toMatchObject({ exitCode: 0, pending: false, calls: 3, waited: 10_000 })
  // Never finalizes within 120 s: 25 calls (0, 5, …, 120 s), pending, exit 0.
  expect(await run([{ status: 'confirmed' }])).toMatchObject({ exitCode: 0, pending: true, calls: 25, waited: 120_000 })
  // Finalized but failed, or expired without landing: exit 1 at once.
  expect(await run([{ status: 'finalized', outcome: 'failed' }])).toMatchObject({ exitCode: 1, pending: false, calls: 1 })
  expect(await run([{ status: 'expired', outcome: 'expired' }])).toMatchObject({ exitCode: 1, pending: false, calls: 1 })
})
