import { keccak256, stringToHex } from 'viem';
import type { RulesManifest } from './rules.js';

// Versioned development policy definitions, not approvals of provider semantics.
export const DEVELOPMENT_POLICIES={
  quotePolicyHash:keccak256(stringToHex('UNAPPROVED-DIAGNOSTIC:quoted-outcome-price-no-conversion-v1')),
  quantityPolicyHash:keccak256(stringToHex('UNAPPROVED-DIAGNOSTIC:exact-18-decimal-claims-floor-total-1000-lots-v1')),
  timestampPolicyHash:keccak256(stringToHex('preserve-source-ms-floor-seconds-freeze-published-recheck-30s-v1')),
  failurePolicyHash:keccak256(stringToHex('UNAPPROVED-DIAGNOSTIC:valid-only-no-fabricated-time-v1')),
};
// User-selected local policy. A different failure hash requires a new local listing/domain.
const INVALID_DEPTH_FAILURE_POLICY=keccak256(stringToHex('UNAPPROVED-DIAGNOSTIC:fresh-invalid-zero-price-impacts-preserve-depth-v1'));
export function permitsInvalidDepth(rules:RulesManifest):boolean {
  return rules.failurePolicyHash.toLowerCase()===INVALID_DEPTH_FAILURE_POLICY;
}
export type SnapshotEvidence={bookBody:string;metadata:unknown;event:unknown;bookReceivedAtMs:bigint;
  metadataReceivedAtMs:bigint;eventReceivedAtMs:bigint};
