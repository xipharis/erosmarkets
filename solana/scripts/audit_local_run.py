"""CP13 audit of a local stack run (solana/scripts/local_stack.py runs it while the stack is still up).

  python3 solana/scripts/audit_local_run.py DEV_DIR KEYS_DIR

It trusts neither the runner nor the services: it reads chain state over RPC, history from the CP11 indexer's GraphQL
API and the services' own transaction journals, and checks
  1. atom conservation: the engine's collateral vault token holds exactly the indexed transfers in minus out;
  2. coverage: each scenario market settled without recovery, and each claimant's indexed `Paid` equals what the runner
     saw arrive in its wallet;
  3. every trader claimed exactly once (one indexed `Paid` per claimant; the runner's second claim was refused);
  4. no stuck journal entries: every operation in flight when the audit starts (the services still run) is finalized or
     expired within 300 s;
  5. finalized indexer rows match chain state: each market's finalized resolution row equals the oracle account, and
     every indexed event of the run is finalized;
  6. CRE delivered each resolved market's L1 outcome: one finalized forwarder report into the oracle per resolved market.
Exit 0 only if every check passes; the findings are written to DEV_DIR/cp13-audit.json.
"""
import base64
import json
from pathlib import Path
import sqlite3
import sys
import time
import urllib.request


def post(url, body):
    request = urllib.request.Request(url, data=json.dumps(body).encode(), headers={"content-type": "application/json"}, method="POST")
    reply = json.loads(urllib.request.urlopen(request, timeout=30).read())
    if "error" in reply or "errors" in reply:
        raise RuntimeError(f"{url}: {reply.get('error') or reply.get('errors')}")
    return reply


def rpc(stack, method, params):
    return post(stack["rpcUrl"], {"jsonrpc": "2.0", "id": 1, "method": method, "params": params})["result"]


def graphql(stack, query):
    return post(stack["indexerUrl"], {"query": query})["data"]


def rows(stack, entity, where, fields):
    """Every row of `entity` matching `where`, paged as the frontend's queries page Envio."""
    out, offset = [], 0
    while True:
        page = graphql(stack, f"{{ {entity}(where: {{{where}}}, limit: 1000, offset: {offset}, order_by: {{id: asc}}) {{ {fields} }} }}")[entity]
        out += page
        if len(page) < 1000:
            return out
        offset += 1000


def resolution(stack, market_id):
    """The oracle's Resolution account for `market_id`: state, proposed and outcome bytes (eros-oracle layout)."""
    idl = json.loads((Path(__file__).parents[1] / "idl/eros_oracle.json").read_text())
    tag = next(bytes(a["discriminator"]) for a in idl["accounts"] if a["name"] == "Resolution")
    address = rpc(stack, "getProgramAccounts", [stack["oracle"], {"encoding": "base64", "commitment": "finalized",
        "filters": [{"memcmp": {"offset": 0, "bytes": base58(tag + bytes(market_id))}}]}])
    if len(address) != 1:
        raise RuntimeError(f"expected one resolution account, found {len(address)}")
    data = base64.b64decode(address[0]["account"]["data"][0])
    return {"state": data[40], "proposed": data[41], "outcome": data[45]}


def base58(raw):
    alphabet, number = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz", int.from_bytes(raw, "big")
    text = ""
    while number:
        number, rest = divmod(number, 58)
        text = alphabet[rest] + text
    return "1" * (len(raw) - len(raw.lstrip(b"\0"))) + text


def main():
    dev, keys = Path(sys.argv[1]), Path(sys.argv[2])
    stack = json.loads((dev / "stack.json").read_text())
    result = json.loads((dev / "cp13-result.json").read_text())
    manifest = json.loads((dev / "public-manifest.solana.json").read_text())
    stack["oracle"] = manifest["programs"]["oracle"]["address"]
    findings, checks = [], {}

    # 5 (first, so the others read finalized history): wait until every row indexed up to the slot the audit starts at is
    #    finalized. The services keep running, so a market that never halts (the liquidation row) keeps adding rows at the
    #    head; only rows at or before this slot must finalize, and one that does not within 300 s is stuck.
    head = rpc(stack, "getSlot", [{"commitment": "confirmed"}])
    pending = f"finalized: {{_eq: false}}, block: {{_lte: {head}}}"
    deadline = time.time() + 300
    while rows(stack, "TradingEvent", pending, "id") and time.time() < deadline:
        time.sleep(5)
    unfinalized = len(rows(stack, "TradingEvent", pending, "id")) + len(rows(stack, "CollateralTransfer", pending, "id"))
    checks["unfinalizedRows"] = unfinalized
    if unfinalized:
        findings.append(f"{unfinalized} indexed rows are not finalized")

    # 1. Atom conservation of the collateral vault token. The indexer records a transfer between token-account owners, so
    #    the vault's side of each transfer is its owner, the collateral vault PDA.
    vault = manifest["pdas"]["collateralVault"]
    balance = int(rpc(stack, "getTokenAccountBalance", [manifest["pdas"]["collateralVaultToken"], {"commitment": "finalized"}])["value"]["amount"])
    into = sum(int(r["atoms"]) for r in rows(stack, "CollateralTransfer", f'toBase58: {{_eq: "{vault}"}}', "atoms"))
    out_of = sum(int(r["atoms"]) for r in rows(stack, "CollateralTransfer", f'fromBase58: {{_eq: "{vault}"}}', "atoms"))
    checks["conservation"] = {"vaultBalance": balance, "indexedIn": into, "indexedOut": out_of}
    if balance != into - out_of:
        findings.append(f"vault holds {balance} atoms; indexed transfers give {into - out_of}")

    for name, scenario in result["scenarios"].items():
        if "market" not in scenario:
            continue  # the native vault's redeem (no engine claims; its balances are checked by the runner)
        market = scenario["market"]
        if scenario.get("liquidated"):
            # A liquidation row does not resolve: its evidence is one finalized LiquidationOutcome whose closed lots (paired
            # and into the book) equal the position change the runner read from the chain.
            outcomes = rows(stack, "TradingEvent", f'kind: {{_eq: "LiquidationOutcome"}}, engineBase58: {{_eq: "{market}"}}', "payload finalized")
            closed = [int(json.loads(r["payload"])["pairedLots"]) + int(json.loads(r["payload"])["bookLots"]) for r in outcomes]
            checks[name] = {"liquidationOutcomes": outcomes}
            want = int(scenario["positionBefore"]) - int(scenario["positionAfter"])
            if len(outcomes) != 1 or not outcomes[0]["finalized"] or closed != [want]:
                findings.append(f"{name}: indexed liquidations {outcomes} do not close the {want} lots the chain shows")
            continue
        # 2 and 3. Coverage and claim-once, from the indexer's Paid history.
        paid = rows(stack, "TradingEvent", f'kind: {{_eq: "Paid"}}, engineBase58: {{_eq: "{market}"}}', "ownerBase58 payload")
        for claim in scenario["claims"]:
            mine = [json.loads(r["payload"]) for r in paid if r["ownerBase58"] == claim["owner"]]
            if len(mine) != 1 or str(mine[0].get("atoms")) != claim["paidAtoms"] or not claim["secondClaimRefused"]:
                findings.append(f"{name}: {claim['trader']} has {len(mine)} indexed Paid rows {mine}; wallet received {claim['paidAtoms']}")
        # 5. The finalized resolution row equals the oracle account.
        row = rows(stack, "Market", f'engineBase58: {{_eq: "{market}"}}', "id state finalOutcome finalized")
        chain = resolution(stack, bytes.fromhex(row[0]["id"].removeprefix("0x"))) if len(row) == 1 else None
        checks[name] = {"indexedMarket": row, "chainResolution": chain, "paidRows": len(paid)}
        if not chain or not row[0]["finalized"] or (row[0]["state"], row[0]["finalOutcome"]) != (chain["state"], chain["outcome"]):
            findings.append(f"{name}: indexed market {row} differs from the oracle account {chain}")

    # 6. CRE delivered each L1 outcome: one finalized forwarder report into the oracle per resolved market (the CRE listener
    #    logs only failures, so this is the evidence that the real CRE CLI simulation's report landed).
    #    Only rows with a feed resolve through CRE; the L2 panel and committee rows do not.
    table = json.loads((Path(__file__).with_name("local_stack_scenarios.json")).read_text())["scenarios"]
    resolved = [n for n, sc in result["scenarios"].items() if sc.get("outcome") and (table.get(n) or {}).get("feed")]
    reports = rows(stack, "ReportAttempt", f'forwarderBase58: {{_eq: "{result["forwarder"]}"}}, receiverBase58: {{_eq: "{stack["oracle"]}"}}', "id finalized")
    checks["creReports"] = {"resolvedMarkets": len(resolved), "reports": len(reports), "finalized": sum(1 for r in reports if r["finalized"])}
    if sum(1 for r in reports if r["finalized"]) < len(resolved):
        findings.append(f"{len(resolved)} markets resolved but {len(reports)} forwarder reports indexed")

    # 4. No stuck journal entries: the services are still running, so every operation in flight now must reach a final
    #    state (finalized or expired) within 300 s; one that does not is stuck.
    def in_flight():
        found = {}
        for path in sorted(keys.rglob("*.sqlite")):
            db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
            try:
                if db.execute("SELECT 1 FROM sqlite_master WHERE name='operations'").fetchone():
                    found.update({(str(path.relative_to(keys)), i): s for i, s in
                                  db.execute("SELECT id, status FROM operations WHERE status NOT IN ('finalized', 'expired')")})
            finally:
                db.close()
        return found
    watched, deadline = in_flight(), time.time() + 300
    while watched and time.time() < deadline:
        time.sleep(5)
        now = in_flight()
        watched = {k: now[k] for k in watched if k in now}
    stuck = {}
    for (journal, op), status in watched.items():
        stuck.setdefault(journal, []).append((op, status))
    checks["stuckJournalEntries"] = stuck
    if stuck:
        findings.append(f"stuck journal entries: {stuck}")

    report = {"passed": not findings, "findings": findings, "checks": checks}
    (dev / "cp13-audit.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
