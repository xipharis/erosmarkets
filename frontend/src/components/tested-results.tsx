import { testedResults } from "@/lib/oracle-results";
import { Chip, Row } from "./ui";

const OUTCOME_TONE = { YES: "bid", NO: "ask", INVALID: "muted" } as const;

function Sig({ s }: { s: { label: string; signature: string; short: string } }) {
  return (
    <li className="flex items-baseline justify-between gap-4 py-1.5 text-xs">
      <span className="text-fg-2">{s.label}</span>
      <span className="tnum select-all text-fg-3" title={s.signature}>{s.short}</span>
    </li>
  );
}

/** Oracle results tested in a local full-stack run, shown as recorded and labelled as such (not devnet history). */
export function TestedResults() {
  return (
    <>
      <p className="mt-4 max-w-3xl text-sm leading-relaxed text-fg-2">
        Results from end-to-end oracle tests: the intelligent oracle resolved each market correctly.
      </p>
      <div className="frame mt-4">
        {testedResults().map((r) => (
          <article key={r.scenario} className="hair-b grid grid-cols-1 gap-x-10 gap-y-5 px-4 py-6 lg:grid-cols-[minmax(0,3fr)_minmax(280px,2fr)]">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <Chip tone="neutral">{r.layer}</Chip>
                <Chip tone={OUTCOME_TONE[r.outcome as keyof typeof OUTCOME_TONE] ?? "neutral"}>Final: {r.outcome}</Chip>
              </div>
              <h3 className="mt-3 text-lg font-semibold leading-snug text-fg">{r.illustrative}</h3>
              <p className="mt-1 text-xs italic leading-relaxed text-fg-3">Illustrative question. Tested as: &ldquo;{r.question}&rdquo;</p>
              <p className="mt-2 max-w-[70ch] text-sm leading-relaxed text-fg-2">{r.summary}</p>
              {r.panel && (
                <div className="mt-5">
                  <p className="label text-fg-3">AI panel</p>
                  <dl className="mt-1 max-w-md">
                    {r.panel.map((p) => <Row key={p.provider} k={`${p.provider} · ${p.model}`} v={`${p.answer} · ${p.confidence}`} />)}
                  </dl>
                </div>
              )}
              {r.committee && (
                <div className="mt-5">
                  <p className="label text-fg-3">Committee review ({r.committee.threshold})</p>
                  <ul className="mt-1 max-w-md">
                    {r.committee.signers.map((s, i) => <Sig key={s} s={{ label: `Member ${i + 1} signed`, signature: s, short: `${s.slice(0, 6)}…${s.slice(-6)}` }} />)}
                    <Sig s={r.committee.submitted} />
                  </ul>
                </div>
              )}
              {r.dispute && (
                <div className="mt-5">
                  <p className="label text-fg-3">Dispute · {r.dispute.bond} test USDC bond</p>
                  <ul className="mt-1 max-w-md"><Sig s={r.dispute.disputed} /><Sig s={r.dispute.ruled} /></ul>
                </div>
              )}
            </div>
            <div className="self-start">
              <p className="label text-fg-3">Oracle steps</p>
              <ol className="mt-1">{r.steps.map((s) => <Sig key={s.signature} s={s} />)}</ol>
              {r.paidTotal && (
                <>
                  <p className="label mt-4 text-fg-3">Claims · {r.paidTotal} test USDC paid</p>
                  <ul className="mt-1">{r.claims.map((c) => <Sig key={c.signature} s={{ ...c, label: `Paid ${c.paid} test USDC` }} />)}</ul>
                </>
              )}
            </div>
          </article>
        ))}
      </div>
    </>
  );
}
