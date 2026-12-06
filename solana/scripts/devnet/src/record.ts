// The deployment record: public values only (addresses, signatures, slots, hashes). Every step records what it did,
// so a rerun skips finished steps after re-checking them on chain. Written to tmp/devnet/<cluster>/record.json
// (git-ignored); docs_port/DEVNET_DEPLOYMENT.md is generated from it.
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { REPO, type Cluster } from './env.ts';

export type StepRecord = { at: string; signatures: string[]; slot?: string; values: Record<string, string> };
export type DeploymentRecord = { cluster: Cluster; genesisHash: string; steps: Record<string, StepRecord> };

export function recordPath(cluster: Cluster) { return join(REPO, 'tmp', 'devnet', cluster, 'record.json'); }

export function loadRecord(cluster: Cluster, genesisHash: string): DeploymentRecord {
  const path = recordPath(cluster);
  if (!existsSync(path)) return { cluster, genesisHash, steps: {} };
  const r = JSON.parse(readFileSync(path, 'utf8')) as DeploymentRecord;
  // A local validator restarts with a new genesis: an old local record does not describe it.
  if (r.genesisHash !== genesisHash) {
    if (cluster === 'devnet') throw new Error(`record genesis ${r.genesisHash} is not this cluster's ${genesisHash}`);
    return { cluster, genesisHash, steps: {} };
  }
  return r;
}

export function saveRecord(r: DeploymentRecord) {
  const path = recordPath(r.cluster);
  mkdirSync(join(path, '..'), { recursive: true, mode: 0o700 });
  writeFileSync(path + '.tmp', JSON.stringify(r, null, 2) + '\n', { mode: 0o600 });
  renameSync(path + '.tmp', path);
}

/** Records a finished step. Values are stringified (bigints, addresses). */
export function done(r: DeploymentRecord, step: string, signatures: string[], values: Record<string, unknown>, slot?: bigint) {
  r.steps[step] = {
    at: new Date().toISOString(), signatures,
    ...(slot !== undefined && { slot: slot.toString() }),
    values: Object.fromEntries(Object.entries(values).map(([k, v]) => [k, String(v)])),
  };
  saveRecord(r);
}

export const value = (r: DeploymentRecord, step: string, key: string): string => {
  const v = r.steps[step]?.values[key];
  if (v === undefined) throw new Error(`record has no ${step}.${key}; run that step first`);
  return v;
};
