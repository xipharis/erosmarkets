# CRE listener

Scans finalized `ResolutionRequested` events from `eros-oracle` into a durable queue and triggers the CRE resolution workflow (`../resolution/solana`) for each request. Requests retire only from finalized oracle state, so a restart replays nothing twice.

```sh
SOLANA_SERVICE_CONFIG=<listener-config.json> npm run start:solana
npm run test:solana                              # the listener's workflow test
```

Locally the workflow is simulated with the CRE CLI and Chainlink's simulation forwarder (`solana/scripts/cre/`); production delivery by a CRE DON uses CRE's Solana Write capability to `on_report` and needs a CRE account and workflow-owner credentials.
