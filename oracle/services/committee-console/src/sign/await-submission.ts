/** `submit`'s finish (CP14): each `submit` call resumes the same journal record, so wait for finality up to `waitMs`,
 * checking every `everyMs`. Exit 0 when it landed or is still in flight (pending: rerun `submit` with the same bundle to
 * finish, nothing is resent); exit 1 only when it finalized as failed or expired. */
export async function awaitSubmission<T extends { status: string; outcome?: string }>(submit: () => Promise<T>,
  o: { waitMs: number; everyMs: number; sleep: (ms: number) => Promise<unknown>; now: () => number }) {
  const start = o.now()
  let record = await submit()
  while (record.status !== 'finalized' && record.status !== 'expired' && o.now() - start < o.waitMs) {
    await o.sleep(o.everyMs)
    record = await submit()
  }
  const final = record.status === 'finalized' || record.status === 'expired'
  return { record, pending: !final, exitCode: final && record.outcome !== 'succeeded' ? 1 : 0 }
}
