# CP10 audit: exact focused-validation commands (2026-12-02)

These are V's executed commands on the final runtime source before G's documentation edits, transcribed from the retained `commands.json`. All durations in V's receipt tables are measured command wall time; the reused agent probes at the end carry no additional timing claim. Agent test-runner durations are labeled separately in [CP10-validation.md](CP10-validation.md#cp10-audit-consolidation-2026-12-02). No command was rerun to produce this appendix.

The owner approved focused validation using valid A–F receipts and unchanged baselines. Both production images and the native Linux test image passed; the failed setup attempts below remain part of the record. Image source comparisons cover the 69 pre-documentation changed/new files. Post-edit R14 results are recorded in the main receipt.

All literal RPC endpoints below are loopback test overrides, not the ignored development credential. `EROS_CU_WRITE` and validator focus filters were unset. Recorded environment:

```json
{
  "PATH": "/Users/phantomxsd/.cre/bin:/Users/phantomxsd/erosmarkets/packages/pricefeed/node_modules/node/bin:/Users/phantomxsd/.local/share/solana/install/active_release/bin:/Users/phantomxsd/.avm/bin:/private/tmp/eros-audit-reference/bin:/Users/phantomxsd/.cargo/bin:/Users/phantomxsd/.foundry/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
  "TMPDIR": "/private/tmp",
  "CARGO_PROFILE_DEV_DEBUG": "0",
  "CARGO_INCREMENTAL": "0",
  "RUSTUP_TOOLCHAIN": "1.96.0",
  "SOLANA_NATIVE_RPC": "http://127.0.0.1:1"
}
```

## Results

| Receipt | Exit | Wall seconds | Working directory |
|---|---:|---:|---|
| [buildx-cleanup-verify](#buildx-cleanup-verify) | 0 | 0.167 | `/Users/phantomxsd/erosmarkets` |
| [buildx-cleanup](#buildx-cleanup) | 0 | 2.496 | `/Users/phantomxsd/erosmarkets` |
| [colima-stop](#colima-stop) | 0 | 12.988 | `/Users/phantomxsd/erosmarkets` |
| [docker-evm-base-platform](#docker-evm-base-platform) | 1 | 0.084 | `/Users/phantomxsd/erosmarkets` |
| [docker-evm-build](#docker-evm-build) | 1 | 8.935 | `/Users/phantomxsd/erosmarkets` |
| [docker-evm-buildkit](#docker-evm-buildkit) | 0 | 513.517 | `/Users/phantomxsd/erosmarkets` |
| [docker-evm-runtime](#docker-evm-runtime) | 0 | 12.030 | `/Users/phantomxsd/erosmarkets` |
| [docker-pull-bun-amd64](#docker-pull-bun-amd64) | 0 | 3.326 | `/Users/phantomxsd/erosmarkets` |
| [docker-pull-foundry-amd64](#docker-pull-foundry-amd64) | 0 | 2.208 | `/Users/phantomxsd/erosmarkets` |
| [docker-pull-node-amd64](#docker-pull-node-amd64) | 0 | 3.417 | `/Users/phantomxsd/erosmarkets` |
| [docker-solana-build](#docker-solana-build) | 0 | 817.222 | `/Users/phantomxsd/erosmarkets` |
| [docker-solana-runtime](#docker-solana-runtime) | 0 | 4.551 | `/Users/phantomxsd/erosmarkets` |
| [evm-diff-review](#evm-diff-review) | 0 | 0.059 | `/Users/phantomxsd/erosmarkets` |
| [evm-image-source-match](#evm-image-source-match) | 0 | 9.815 | `/Users/phantomxsd/erosmarkets` |
| [image-platform-identity](#image-platform-identity) | 0 | 0.736 | `/Users/phantomxsd/erosmarkets` |
| [keeper-test](#keeper-test) | 0 | 1.229 | `/Users/phantomxsd/erosmarkets/oracle/services/keeper` |
| [linux-arm64-image](#linux-arm64-image) | 0 | 256.116 | `/Users/phantomxsd/erosmarkets` |
| [linux-image-source-match-retry](#linux-image-source-match-retry) | 0 | 0.856 | `/Users/phantomxsd/erosmarkets` |
| [linux-image-source-match](#linux-image-source-match) | 1 | 0.523 | `/Users/phantomxsd/erosmarkets` |
| [linux-pricefeed-runtime](#linux-pricefeed-runtime) | 0 | 0.259 | `/Users/phantomxsd/erosmarkets` |
| [market-ops-clippy](#market-ops-clippy) | 0 | 18.296 | `/Users/phantomxsd/erosmarkets/solana` |
| [native-root-linux](#native-root-linux) | 0 | 0.654 | `/Users/phantomxsd/erosmarkets` |
| [policy-generation-retry](#policy-generation-retry) | 0 | 3.374 | `/private/tmp/eros-cp10-v-policy-laNE0I` |
| [policy-generation](#policy-generation) | 1 | 0.237 | `/private/tmp/eros-cp10-v-policy-laNE0I` |
| [pricefeed-linux-test](#pricefeed-linux-test) | 0 | 73.728 | `/Users/phantomxsd/erosmarkets` |
| [resolution-validator](#resolution-validator) | 0 | 112.673 | `/Users/phantomxsd/erosmarkets` |
| [solana-image-source-match](#solana-image-source-match) | 0 | 0.672 | `/Users/phantomxsd/erosmarkets` |
| [status-pre-G](#status-pre-G) | 0 | 0.494 | `/Users/phantomxsd/erosmarkets` |
| [unchanged-baseline-proof](#unchanged-baseline-proof) | 0 | 0.108 | `/Users/phantomxsd/erosmarkets` |

## buildx-cleanup-verify

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **0.167 s wall time**.

```sh
python3 - <<'CLEAN'
import subprocess,json,shutil
from pathlib import Path
containers=subprocess.check_output(['docker','ps','-a','--format','{{.Names}}'],text=True).splitlines()
volumes=subprocess.check_output(['docker','volume','ls','--format','{{.Name}}'],text=True).splitlines()
ownedContainer='buildx_buildkit_cp10-f-qsitqbof0'; ownedVolume=ownedContainer+'_state'
assert ownedContainer not in containers
assert ownedVolume not in volumes
path=Path('/private/tmp/cp10-f-buildx-qsitqbof')
assert path.is_dir() and not path.is_symlink()
shutil.rmtree(path)
print(json.dumps({'ownedContainerAbsent':True,'ownedVolumeAbsent':True,'temporaryToolRootRemoved':True}))
CLEAN
```

## buildx-cleanup

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **2.496 s wall time**.

```sh
env -u DOCKER_CONTEXT -u DOCKER_TLS -u DOCKER_TLS_VERIFY -u DOCKER_CERT_PATH DOCKER_CONFIG=/private/tmp/cp10-f-buildx-qsitqbof/docker BUILDX_CONFIG=/private/tmp/cp10-f-buildx-qsitqbof/buildx DOCKER_HOST=unix:///Users/phantomxsd/.colima/default/docker.sock /private/tmp/cp10-f-buildx-qsitqbof/buildx-v0.39.1.darwin-arm64 rm --force cp10-f-qsitqbof
```

## colima-stop

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **12.988 s wall time**.

```sh
colima stop
```

## docker-evm-base-platform

CWD: `/Users/phantomxsd/erosmarkets`. Exit **1**; **0.084 s wall time**.

```sh
python3 - <<'ARCH'
import json,subprocess
names=['node:24.21.0-bookworm-slim','oven/bun:1.3.13-debian','ghcr.io/foundry-rs/foundry:v1.8.3']
for name in names:
 d=json.loads(subprocess.check_output(['docker','image','inspect',name],text=True))[0]
 print(json.dumps({'name':name,'os':d['Os'],'arch':d['Architecture'],'id':d['Id'],'repoDigests':d['RepoDigests']}))
 assert d['Os']=='linux' and d['Architecture']=='amd64',name
ARCH
```

## docker-evm-build

CWD: `/Users/phantomxsd/erosmarkets`. Exit **1**; **8.935 s wall time**.

```sh
docker build --platform linux/amd64 -t eros-cp10-v-evm:20261202 .
```

## docker-evm-buildkit

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **513.517 s wall time**.

```sh
env -u DOCKER_CONTEXT -u DOCKER_TLS -u DOCKER_TLS_VERIFY -u DOCKER_CERT_PATH DOCKER_CONFIG=/private/tmp/cp10-f-buildx-qsitqbof/docker BUILDX_CONFIG=/private/tmp/cp10-f-buildx-qsitqbof/buildx DOCKER_HOST=unix:///Users/phantomxsd/.colima/default/docker.sock /private/tmp/cp10-f-buildx-qsitqbof/buildx-v0.39.1.darwin-arm64 build --builder cp10-f-qsitqbof --platform linux/amd64 --load -t eros-cp10-v-evm:20261202 .
```

## docker-evm-runtime

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **12.030 s wall time**.

```sh
docker image inspect eros-cp10-v-evm:20261202 --format '{{.RepoTags}} {{.Os}}/{{.Architecture}} {{.Id}}' && docker run --rm --platform linux/amd64 -e SOLANA_NATIVE_RPC=http://127.0.0.1:1 --workdir /app --entrypoint sh eros-cp10-v-evm:20261202 -c 'node --version && npm --version && bun --version && cast --version && test -x packages/pricefeed/node_modules/.bin/node && packages/pricefeed/node_modules/.bin/node --version && packages/pricefeed/node_modules/node/bin/node --version && test ! -e .env && test ! -e frontend/.env.local && node --input-type=module -e '\''import assert from "node:assert/strict"; import {createRequire} from "node:module"; import {DatabaseSync} from "node:sqlite"; assert.equal(process.platform,"linux"); assert.equal(process.arch,"x64"); const require=createRequire("/app/packages/pricefeed/package.json"); require("@solana/web3.js"); require("bigint-buffer"); const db=new DatabaseSync(":memory:"); db.close(); const entry=await import("./scripts/ops/render-entrypoint.mjs"); assert.equal(typeof entry.installSecrets,"function"); await import("./scripts/ops/market-supervisor.mjs"); console.log(JSON.stringify({platform:process.platform,arch:process.arch,node:process.version,runtimeChecks:5}));'\'''
```

## docker-pull-bun-amd64

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **3.326 s wall time**.

```sh
docker pull --platform linux/amd64 oven/bun:1.3.13-debian
```

## docker-pull-foundry-amd64

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **2.208 s wall time**.

```sh
docker pull --platform linux/amd64 ghcr.io/foundry-rs/foundry:v1.8.3
```

## docker-pull-node-amd64

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **3.417 s wall time**.

```sh
docker pull --platform linux/amd64 node:24.21.0-bookworm-slim
```

## docker-solana-build

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **817.222 s wall time**.

```sh
docker build --platform linux/amd64 --target solana -t eros-cp10-v-solana:20261202 .
```

## docker-solana-runtime

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **4.551 s wall time**.

```sh
docker run --rm --platform linux/amd64 -e SOLANA_NATIVE_RPC=http://127.0.0.1:1 --workdir /app --entrypoint sh eros-cp10-v-solana:20261202 -c 'node --version && npm --version && bun --version && test -x packages/pricefeed/node_modules/.bin/node && packages/pricefeed/node_modules/.bin/node --version && packages/pricefeed/node_modules/node/bin/node --version && test ! -e .env && test ! -e frontend/.env.local && node --check oracle/services/market-ops/out/solana-main.js && node --input-type=module -e '\''import assert from "node:assert/strict"; const m=await import("./oracle/services/market-ops/out/solana-main.js"); for (const key of ["prepareSolanaServices","runSolanaServices","runSolanaJobs"]) assert.equal(typeof m[key],"function"); const s=await import("./scripts/ops/solana-supervisor.mjs"); assert.equal(typeof s.superviseSolana,"function"); console.log("runtime exports: 4/4");'\'''
```

## evm-diff-review

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **0.059 s wall time**.

```sh
git diff 046f0c5 -- contracts oracle/src oracle/services/panel-runner/src/runner.ts oracle/services/watchdog/src Dockerfile
```

## evm-image-source-match

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **9.815 s wall time**.

```sh
python3 - <<'HASH'
import subprocess,json,hashlib,sys
from pathlib import Path
root=Path('/Users/phantomxsd/erosmarkets')
paths=set(x.decode() for x in subprocess.check_output(['git','diff','--name-only','-z','f4d47f5'],cwd=root).split(b'\0') if x)
paths.update(x.decode() for x in subprocess.check_output(['git','ls-files','--others','--exclude-standard','-z'],cwd=root).split(b'\0') if x)
paths=sorted(p for p in paths if (root/p).is_file())
expected={p:hashlib.sha256((root/p).read_bytes()).hexdigest() for p in paths}
js='import fs from "node:fs"; import crypto from "node:crypto"; const paths=JSON.parse(fs.readFileSync(0,"utf8")); console.log(JSON.stringify(Object.fromEntries(paths.map(p=>[p,fs.existsSync(p)?crypto.createHash("sha256").update(fs.readFileSync(p)).digest("hex"):null]))));'
for name,platform in [["eros-cp10-v-evm:20261202","linux/amd64"]]:
 result=subprocess.run(['docker','run','-i','--rm','--platform',platform,'--workdir','/app','--entrypoint','node',name,'--input-type=module','-e',js],input=json.dumps(paths),text=True,capture_output=True)
 if result.returncode:
  print(result.stderr); sys.exit(result.returncode)
 actual=json.loads(result.stdout)
 mismatch=[p for p in paths if actual.get(p)!=expected[p]]
 print(json.dumps({'image':name,'platform':platform,'source_files':len(paths),'mismatches':mismatch}))
 if mismatch: sys.exit(1)
HASH
```

## image-platform-identity

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **0.736 s wall time**.

```sh
docker image inspect eros-cp10-v-solana:20261202 eros-cp10-v-pricefeed:arm64 --format '{{.RepoTags}} {{.Os}}/{{.Architecture}} {{.Id}}' && docker run --rm --platform linux/amd64 --entrypoint node eros-cp10-v-solana:20261202 -p 'JSON.stringify({platform:process.platform,arch:process.arch,node:process.version})' && docker run --rm --platform linux/arm64 --entrypoint node eros-cp10-v-pricefeed:arm64 -p 'JSON.stringify({platform:process.platform,arch:process.arch,node:process.version})'
```

## keeper-test

CWD: `/Users/phantomxsd/erosmarkets/oracle/services/keeper`. Exit **0**; **1.229 s wall time**.

```sh
bun run test
```

## linux-arm64-image

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **256.116 s wall time**.

```sh
docker build --platform linux/arm64 -f artifacts/port/CP10/validation/Dockerfile.tests-arm64 -t eros-cp10-v-pricefeed:arm64 .
```

## linux-image-source-match-retry

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **0.856 s wall time**.

```sh
python3 - <<'HASH'
import subprocess,json,hashlib,sys
from pathlib import Path
root=Path('/Users/phantomxsd/erosmarkets')
paths=set(x.decode() for x in subprocess.check_output(['git','diff','--name-only','-z','f4d47f5'],cwd=root).split(b'\0') if x)
paths.update(x.decode() for x in subprocess.check_output(['git','ls-files','--others','--exclude-standard','-z'],cwd=root).split(b'\0') if x)
paths=sorted(p for p in paths if (root/p).is_file())
expected={p:hashlib.sha256((root/p).read_bytes()).hexdigest() for p in paths}
js='import fs from "node:fs"; import crypto from "node:crypto"; const paths=JSON.parse(fs.readFileSync(0,"utf8")); console.log(JSON.stringify(Object.fromEntries(paths.map(p=>[p,fs.existsSync(p)?crypto.createHash("sha256").update(fs.readFileSync(p)).digest("hex"):null]))));'
for name,platform in [["eros-cp10-v-pricefeed:arm64","linux/arm64"]]:
 result=subprocess.run(['docker','run','-i','--rm','--platform',platform,'--workdir','/app','--entrypoint','node',name,'--input-type=module','-e',js],input=json.dumps(paths),text=True,capture_output=True)
 if result.returncode:
  print(result.stderr); sys.exit(result.returncode)
 actual=json.loads(result.stdout)
 mismatch=[p for p in paths if actual.get(p)!=expected[p]]
 print(json.dumps({'image':name,'platform':platform,'source_files':len(paths),'mismatches':mismatch}))
 if mismatch: sys.exit(1)
HASH
```

## linux-image-source-match

CWD: `/Users/phantomxsd/erosmarkets`. Exit **1**; **0.523 s wall time**.

```sh
python3 - <<'HASH'
import subprocess,json,hashlib,sys
from pathlib import Path
root=Path('/Users/phantomxsd/erosmarkets')
paths=set(x.decode() for x in subprocess.check_output(['git','diff','--name-only','-z','f4d47f5'],cwd=root).split(b'\0') if x)
paths.update(x.decode() for x in subprocess.check_output(['git','ls-files','--others','--exclude-standard','-z'],cwd=root).split(b'\0') if x)
paths=sorted(p for p in paths if (root/p).is_file())
expected={p:hashlib.sha256((root/p).read_bytes()).hexdigest() for p in paths}
js='import fs from "node:fs"; import crypto from "node:crypto"; const paths=JSON.parse(fs.readFileSync(0,"utf8")); console.log(JSON.stringify(Object.fromEntries(paths.map(p=>[p,fs.existsSync(p)?crypto.createHash("sha256").update(fs.readFileSync(p)).digest("hex"):null]))));'
for name,platform in [["eros-cp10-v-pricefeed:arm64","linux/arm64"]]:
 result=subprocess.run(['docker','run','--rm','--platform',platform,'--workdir','/app','--entrypoint','node',name,'--input-type=module','-e',js],input=json.dumps(paths),text=True,capture_output=True,check=True)
 actual=json.loads(result.stdout)
 mismatch=[p for p in paths if actual.get(p)!=expected[p]]
 print(json.dumps({'image':name,'platform':platform,'source_files':len(paths),'mismatches':mismatch}))
 if mismatch: sys.exit(1)
HASH
```

## linux-pricefeed-runtime

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **0.259 s wall time**.

```sh
docker run --rm --platform linux/arm64 --entrypoint sh eros-cp10-v-pricefeed:arm64 -c 'node --version && test -x packages/pricefeed/node_modules/.bin/node && packages/pricefeed/node_modules/.bin/node --version && packages/pricefeed/node_modules/node/bin/node --version && python3 --version && test ! -e .env && test ! -e frontend/.env.local && cd packages/pricefeed && node --input-type=module -e '\''import {DatabaseSync} from "node:sqlite"; import "@solana/web3.js"; import "bigint-buffer"; const db=new DatabaseSync(":memory:"); db.close(); console.log("sqlite/web3/bigint imports: 3/3");'\'''
```

## market-ops-clippy

CWD: `/Users/phantomxsd/erosmarkets/solana`. Exit **0**; **18.296 s wall time**.

```sh
cargo clippy -p eros-oracle-tests --test cp10_market_ops -- -D warnings
```

## native-root-linux

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **0.654 s wall time**.

```sh
docker run --rm --platform linux/arm64 -e SOLANA_NATIVE_RPC=http://127.0.0.1:1 --workdir /app --entrypoint node eros-cp10-v-pricefeed:arm64 --test packages/pricefeed/dist/test/native-dex.test.js
```

## policy-generation-retry

CWD: `/private/tmp/eros-cp10-v-policy-laNE0I`. Exit **0**; **3.374 s wall time**.

```sh
export TSX_TSCONFIG_PATH=/Users/phantomxsd/erosmarkets/frontend/tsconfig.json
node --import /Users/phantomxsd/erosmarkets/frontend/node_modules/tsx/dist/loader.mjs /Users/phantomxsd/erosmarkets/frontend/scripts/privy-policies.ts && node --import /Users/phantomxsd/erosmarkets/frontend/node_modules/tsx/dist/loader.mjs /Users/phantomxsd/erosmarkets/frontend/scripts/privy-policies.ts --solana /Users/phantomxsd/erosmarkets/frontend/src/config/public-manifest.solana.json /Users/phantomxsd/erosmarkets/services/automation/solana.example.json && for policy in eros-trade eros-protect eros-solana-trade eros-solana-protect; do cmp privy-policies/$policy.json /Users/phantomxsd/erosmarkets/frontend/privy-policies/$policy.json || exit 1; done
```

## policy-generation

CWD: `/private/tmp/eros-cp10-v-policy-laNE0I`. Exit **1**; **0.237 s wall time**.

```sh
node --import /Users/phantomxsd/erosmarkets/frontend/node_modules/tsx/dist/loader.mjs /Users/phantomxsd/erosmarkets/frontend/scripts/privy-policies.ts && node --import /Users/phantomxsd/erosmarkets/frontend/node_modules/tsx/dist/loader.mjs /Users/phantomxsd/erosmarkets/frontend/scripts/privy-policies.ts --solana /Users/phantomxsd/erosmarkets/frontend/src/config/public-manifest.solana.json /Users/phantomxsd/erosmarkets/services/automation/solana.example.json && for policy in eros-trade eros-protect eros-solana-trade eros-solana-protect; do cmp privy-policies/$policy.json /Users/phantomxsd/erosmarkets/frontend/privy-policies/$policy.json || exit 1; done
```

## pricefeed-linux-test

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **73.728 s wall time**.

```sh
docker run --rm --name eros-cp10-v-pricefeed --platform linux/arm64 -e SOLANA_NATIVE_RPC=http://127.0.0.1:1 --entrypoint npm eros-cp10-v-pricefeed:arm64 test --prefix packages/pricefeed
```

## resolution-validator

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **112.673 s wall time**.

```sh
bash oracle/services/panel-runner/test/solana-validator.sh
```

## solana-image-source-match

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **0.672 s wall time**.

```sh
python3 - <<'HASH'
import subprocess,json,hashlib,sys
from pathlib import Path
root=Path('/Users/phantomxsd/erosmarkets')
paths=set(x.decode() for x in subprocess.check_output(['git','diff','--name-only','-z','f4d47f5'],cwd=root).split(b'\0') if x)
paths.update(x.decode() for x in subprocess.check_output(['git','ls-files','--others','--exclude-standard','-z'],cwd=root).split(b'\0') if x)
paths=sorted(p for p in paths if (root/p).is_file())
expected={p:hashlib.sha256((root/p).read_bytes()).hexdigest() for p in paths}
js='import fs from "node:fs"; import crypto from "node:crypto"; const paths=JSON.parse(fs.readFileSync(0,"utf8")); console.log(JSON.stringify(Object.fromEntries(paths.map(p=>[p,fs.existsSync(p)?crypto.createHash("sha256").update(fs.readFileSync(p)).digest("hex"):null]))));'
for name,platform in [["eros-cp10-v-solana:20261202","linux/amd64"]]:
 result=subprocess.run(['docker','run','-i','--rm','--platform',platform,'--workdir','/app','--entrypoint','node',name,'--input-type=module','-e',js],input=json.dumps(paths),text=True,capture_output=True)
 if result.returncode:
  print(result.stderr); sys.exit(result.returncode)
 actual=json.loads(result.stdout)
 mismatch=[p for p in paths if actual.get(p)!=expected[p]]
 print(json.dumps({'image':name,'platform':platform,'source_files':len(paths),'mismatches':mismatch}))
 if mismatch: sys.exit(1)
HASH
```

## status-pre-G

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **0.494 s wall time**.

```sh
python3 - <<'CHECK'
import json,hashlib,subprocess
from pathlib import Path
root=Path.cwd(); log=Path('/private/tmp/eros-cp10-v-QkFI1g')
before=json.loads((log/'tree-before.json').read_text())
changed=[p for p,h in before.items() if not (root/p).is_file() or hashlib.sha256((root/p).read_bytes()).hexdigest()!=h]
status=subprocess.check_output(['git','status','--porcelain'],text=True)
(log/'status-pre-G.txt').write_text(status)
print(status)
print(json.dumps({'checkedFiles':len(before),'changedSinceVStart':changed,'porcelainUnchanged':status==(log/'status-before.txt').read_text()}))
assert not changed
assert status==(log/'status-before.txt').read_text()
CHECK
```

## unchanged-baseline-proof

CWD: `/Users/phantomxsd/erosmarkets`. Exit **0**; **0.108 s wall time**.

```sh
git diff --exit-code f4d47f5 -- contracts oracle/src reference packages/chain packages/risk-sdk oracle/packages scripts/e2e solana/programs solana/idl solana/crates solana/Cargo.lock solana/snapshots && git diff --check
```

The temporary Buildx builder/container/volume/tool root were removed, and Colima was restored to its initially stopped state. No runtime source, tests, manifests or docs were changed by V. No commit, push, deployment or public spending occurred.

## Reused D diagnostic probes

These are the original quoted-heredoc commands from D's command-execution history, copied without executing them again. Both ran from `/Users/phantomxsd/erosmarkets` and their wrappers exited **0**. The snapshot probe deliberately asserts numeric-slot child exit **1** and ROOT child exit **0**; the lock probe asserts exclusion while a separately running owned validator restarts. These are reused local diagnostics, not fresh V tests.

### snapshot-regression

```sh
python3 - <<'PY'
import pathlib,json
p=pathlib.Path('/tmp/eros-cp10-d-snapshot-regression.log')
for line in p.read_text().splitlines():
 try:
  r=json.loads(line)
  if 'exit' in r:
   print({k:v for k,v in r.items() if k != 'stderr'})
   print('\n'.join(r['stderr'].splitlines()[-4:]))
 except ValueError:
  print(line)
PY
rg -n 'exited|panicked|test result' /tmp/eros-cp10-d-native-baseline.log | tail -8
```

### port-lock

```sh
tail -2 /tmp/eros-cp10-d-port-lock.log
rg -n 'create-snapshot exited|test result|panicked' /tmp/eros-cp10-d-native-final-lock.log | tail -4
```
