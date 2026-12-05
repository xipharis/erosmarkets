"""CP13: the whole Solana product on one private validator, and its market-lifecycle scenarios.

  python3 solana/scripts/local_stack.py --scenario perp_yes[,...]|all [--chaos]  run scenarios, then the audit (R11)
  python3 solana/scripts/local_stack.py --scenario all --parallel [--chaos]       one stack per scenario, all at once
  python3 solana/scripts/local_stack.py                                       bring the stack up for a person
  python3 solana/scripts/local_stack.py advance --to wind-down|reduce-only|halt|resolved

It orchestrates existing pieces and reimplements none: the CP13 setup test (cargo test cp13_local_stack: deployment and
listing through the World helpers) hands off, through the validator driver (solana/scripts/native_validator.ts), to the
runner (frontend/tests/support/cp13-stack.mts), which starts the shipped services and the CP11 indexer and runs the
scenario rows (solana/scripts/local_stack_scenarios.json). Up mode then serves the app (frontend/scripts/solana-dev-app.sh).
Keys live only in a private temporary directory outside the repository, removed on exit. See docs_port/LOCAL_RUNBOOK.md.
"""
import argparse
import json
import os
from pathlib import Path
import random
import re
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
DEV = ROOT / "tmp" / "solana-dev"
TABLE = json.loads((Path(__file__).with_name("local_stack_scenarios.json")).read_text())["scenarios"]
# The forwarder state the pinned CRE CLI simulation uses for solana-devnet (as oracle/services/panel-runner/test/solana-validator.sh).
CRE_CHAINS = "https://raw.githubusercontent.com/smartcontractkit/cre-cli/v1.36.0/cmd/workflow/simulate/chain/solana/supported_chains.go"
NODE_BIN = ROOT / "packages/pricefeed/node_modules/node/bin"
# Services the chaos pass kills (each is restarted by the runner, as a hosted supervisor would).
CHAOS = ("src/solana-main.ts run", "workflows/listen", "watchdog", "panel-runner", "src/main.ts --rpc")


def environment(keys, scenarios, mode):
    env = dict(os.environ, EROS_NATIVE_VALIDATOR="1", EROS_VALIDATOR_LEDGER_SHREDS="400000", EROS_CP13_KEYS=str(keys),
               EROS_CP13_SCENARIOS=",".join(scenarios), EROS_CP13_MODE=mode, CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0",
               EROS_CP10_RUNNER=str(ROOT / "frontend/tests/support/cp13-stack.mts"), TMPDIR=os.environ.get("TMPDIR", "/private/tmp"),
               PATH=f"{NODE_BIN}:{Path.home()}/.local/share/solana/install/active_release/bin:{os.environ['PATH']}",
               CRE_ETH_PRIVATE_KEY=secrets.token_hex(32))
    source = urllib.request.urlopen(CRE_CHAINS, timeout=30).read().decode()
    env["CRE_LOCAL_FORWARDER_STATE"] = re.search(r'SOLANA_DEVNET\.Selector: *"([^"]*)"', source).group(1)
    # The panel runner and watchdog read CREDITED_API_KEY (oracle-sdk KEYS.aicredits); the owner keeps the aicredits.in
    # key in .env as AI_CREDITS_API_KEY (CREDITED_API_KEY wins if set), plus GEMINI_API_KEY and GROQ_API_KEY. No other line
    # of .env is used.
    dotenv = ROOT / ".env"
    found = dict(line.split("=", 1) for line in (dotenv.read_text().splitlines() if dotenv.exists() else []) if "=" in line and not line.startswith("#"))
    key = found.get("CREDITED_API_KEY", "").strip() or found.get("AI_CREDITS_API_KEY", "").strip()
    if key:
        env["CREDITED_API_KEY"] = key
    # The panel's other two providers (oracle-sdk KEYS.google and KEYS.groq).
    for name in ("GEMINI_API_KEY", "GROQ_API_KEY"):
        if found.get(name, "").strip():
            env[name] = found[name].strip()
    return env


def wait(path, process, timeout, key):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if path.exists():
            value = json.loads(path.read_text())
            if value.get(key):
                return value
        if process.poll() is not None:
            raise RuntimeError(f"the stack exited ({process.returncode}); see {path.parent / 'cp13-stack.log'}")
        time.sleep(2)
    raise RuntimeError(f"timed out waiting for {path.name}")


def stop(process):
    if process.poll() is None:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(90)  # the driver stops the validator and removes its ledger
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()


def chaos(process, rng, log):
    """Kill one running service (or the indexer) of the stack's process group; the runner restarts it."""
    rows = subprocess.run(["ps", "-o", "pid=,pgid=,command=", "-g", str(process.pid)], capture_output=True, text=True).stdout.splitlines()
    targets = [row.split(None, 2) for row in rows if any(name in row for name in CHAOS) and "--once" not in row]
    if targets:
        pid, _, command = rng.choice(targets)
        os.kill(int(pid), signal.SIGKILL)
        log.write(f"{time.strftime('%H:%M:%S')} killed {pid} {command}\n")
        log.flush()


def build(env):
    """Build the CP13 test binary once (a no-op when current) and return its path."""
    out = subprocess.run(["cargo", "+1.96.0", "test", "--manifest-path", str(ROOT / "solana/Cargo.toml"), "-p", "eros-oracle-tests",
                          "--test", "cp13", "--no-run", "--message-format=json"], env=env, capture_output=True, text=True, check=True).stdout
    return next(m["executable"] for m in map(json.loads, out.splitlines())
                if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == "cp13")


def parallel(args, names):
    """One stack per scenario: each has its own validator (the driver takes a free port block), indexer port, keys and
    output directory (tmp/solana-dev/NAME), and runs its own audit. At most `--jobs` stacks run at once (this Mac: 10 cores,
    16 GB; a loaded machine turns confirmation waits into false failures), started 20 s apart so setups do not peak together.
    Exit 0 only if every stack passes."""
    build(environment(Path(tempfile.gettempdir()), names, "scenarios"))
    waiting, running, codes = list(enumerate(names)), {}, {}
    while waiting or running:
        while waiting and len(running) < args.jobs:
            i, name = waiting.pop(0)
            out = DEV / name
            out.mkdir(parents=True, exist_ok=True)
            cmd = [sys.executable, __file__, "--scenario", name, "--out", str(out), "--indexer-port", str(42169 + 1 + i)]
            if args.chaos:
                cmd += ["--chaos", "--seed", str(args.seed + i)]
            running[name] = subprocess.Popen(cmd, stdout=open(out / "launcher.log", "w"), stderr=subprocess.STDOUT)
            print(f"{time.strftime('%H:%M:%S')} started {name}: {out}", flush=True)
            time.sleep(20)
        for name, child in list(running.items()):
            if child.poll() is not None:
                codes[name] = running.pop(name).returncode
                print(f"{time.strftime('%H:%M:%S')} {name}: exit {codes[name]} ({DEV / name / 'launcher.log'})", flush=True)
        time.sleep(5)
    for name in names:
        print(f"{name}: {'pass' if codes[name] == 0 else 'FAIL'} (exit {codes[name]})", flush=True)
    return 0 if all(code == 0 for code in codes.values()) else 1


def run(args):
    names = [n for n in TABLE if not TABLE[n].get("blocked")] if args.scenario in ("all", None) else args.scenario.split(",")
    for n in TABLE:
        if args.scenario in ("all", None) and TABLE[n].get("blocked"):
            print(f"skipping {n}: blocked: {TABLE[n]['blocked']}", flush=True)
    unknown = set(names) - set(TABLE)
    if unknown:
        raise SystemExit(f"unknown scenario: {', '.join(sorted(unknown))}; choose from {', '.join(TABLE)} or all")
    if args.parallel and args.scenario:
        return parallel(args, names)
    # Absolute: the runner and the test binary run from other directories and read it from the environment.
    dev = Path(args.out).resolve()
    dev.mkdir(parents=True, exist_ok=True)
    dev.chmod(0o700)  # the indexer journal refuses a directory others can read
    for stale in ["stack.json", "cp13-result.json", "cp13-audit.json", "cp13-chaos.log", "index.sqlite", "index.sqlite-wal", "index.sqlite-shm", *[p.name for p in dev.glob("journal-*")]]:
        (dev / stale).unlink(missing_ok=True)
    # A short private directory: the CRE CLI refuses a config path over 97 characters, and macOS's TMPDIR
    # (/var/folders/...) is too deep for it.
    keys = Path(tempfile.mkdtemp(prefix="eros-cp13-", dir="/tmp"))
    mode = "scenarios" if args.scenario else "up"
    log = open(dev / "cp13-stack.log", "w")
    env = environment(keys, names, mode)
    env.update(EROS_CP13_OUT=str(dev), EROS_CP13_INDEXER_PORT=str(args.indexer_port))
    # Run the prebuilt test binary, not `cargo test`: cargo holds the build lock while tests run, which would serialize
    # parallel stacks.
    process = subprocess.Popen([build(env), "--ignored", "--exact", "cp13_local_stack", "--nocapture"], cwd=ROOT / "solana/tests/oracle-tests",
                               env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    try:
        stack = wait(dev / "stack.json", process, 3600, "ready")
        print(f"stack ready: rpc {stack['rpcUrl']}, control {stack['controlUrl']}, indexer {stack['indexerUrl']}", flush=True)
        if mode == "up":
            app = subprocess.Popen(["bash", str(ROOT / "frontend/scripts/solana-dev-app.sh")], start_new_session=True)
            print("app on http://localhost:3000; Ctrl-C stops everything", flush=True)
            try:
                app.wait()
            finally:
                stop(app)
            return 0
        rng, chaos_log = random.Random(args.seed), open(dev / "cp13-chaos.log", "w") if args.chaos else None
        deadline = time.time() + 7200
        while not json.loads((dev / "stack.json").read_text()).get("done"):
            if process.poll() is not None or time.time() > deadline:
                raise RuntimeError(f"the scenarios did not finish; see {dev / 'cp13-stack.log'}")
            if chaos_log and rng.random() < 0.2:
                chaos(process, rng, chaos_log)
            time.sleep(15)
        print(json.dumps(json.loads((dev / "cp13-result.json").read_text()), indent=2), flush=True)
        return subprocess.run([sys.executable, str(Path(__file__).with_name("audit_local_run.py")), str(dev), str(keys)]).returncode
    finally:
        stop(process)
        log.close()
        shutil.rmtree(keys, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", nargs="?", choices=["advance"])
    parser.add_argument("--scenario", help="scenario names from local_stack_scenarios.json (comma-separated), or all")
    parser.add_argument("--chaos", action="store_true", help="randomly kill services and the indexer while the scenarios run")
    parser.add_argument("--seed", type=int, default=13, help="the chaos pass's random seed")
    parser.add_argument("--to", choices=["wind-down", "reduce-only", "halt", "resolved"])
    parser.add_argument("--parallel", action="store_true", help="run each scenario on its own stack, several at once")
    parser.add_argument("--jobs", type=int, default=3, help="at most this many parallel stacks at once (default 3)")
    parser.add_argument("--out", default=str(DEV), help="output directory of this stack")
    parser.add_argument("--indexer-port", type=int, default=42169, help="the stack's indexer port")
    args = parser.parse_args()
    if args.command == "advance":
        if not args.to:
            parser.error("advance needs --to")
        control = json.loads((Path(args.out).resolve() / "stack.json").read_text())["controlUrl"]
        request = urllib.request.Request(control + "/advance", data=json.dumps({"to": args.to}).encode(), method="POST")
        print(urllib.request.urlopen(request, timeout=1800).read().decode())
        return 0
    return run(args)


if __name__ == "__main__":
    sys.exit(main())
