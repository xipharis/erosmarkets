# Solana worker only: docker build --target solana .
# The default EVM stages retain the 046f0c5 runtime setup.
FROM --platform=linux/amd64 oven/bun:1.3.13-debian@sha256:550178b0d9fefc73c8758eb1ee9bb7eff90747ba1008d80a5bb76695b3fd9265 AS solana-bun

FROM --platform=linux/amd64 node:24.21.0-bookworm-slim@sha256:51b1100cc2a83d370c6a60952e3f2989c8a43159d0e38586e090f3b3326efefd AS solana
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tar \
 && rm -rf /var/lib/apt/lists/*
COPY --from=solana-bun /usr/local/bin/bun /usr/local/bin/bun
WORKDIR /app

# Build file dependencies before either package manager packs them.
COPY solana/clients solana/clients
COPY packages/chain packages/chain
COPY packages/solana-tx packages/solana-tx
RUN npm ci --prefix solana/clients --ignore-scripts --no-audit --no-fund \
 && npm run build --prefix solana/clients \
 && npm ci --prefix packages/chain --ignore-scripts --no-audit --no-fund \
 && npm run build --prefix packages/chain \
 && npm ci --prefix packages/solana-tx --ignore-scripts --no-audit --no-fund \
 && npm run build --prefix packages/solana-tx
COPY oracle/package.json oracle/bun.lock oracle/
COPY oracle/packages oracle/packages
COPY oracle/services oracle/services
COPY oracle/e2e/package.json oracle/e2e/
COPY oracle/workflows/listen/package.json oracle/workflows/listen/
RUN cd oracle && bun install --frozen-lockfile --ignore-scripts
COPY packages/pricefeed/package.json packages/pricefeed/package-lock.json packages/pricefeed/
RUN npm ci --prefix packages/pricefeed --no-audit --no-fund
# Makers and delegated automation resolve the frontend's frozen runtime graph.
COPY frontend/package.json frontend/package-lock.json frontend/.npmrc frontend/
RUN npm ci --prefix frontend --ignore-scripts --no-audit --no-fund

COPY . .
RUN npm run build --prefix packages/pricefeed \
 && npm run build:solana --prefix oracle/services/market-ops
RUN test ! -e tmp && mkdir -p tmp && grep -qx '/tmp/' .gitignore

ENV NODE_ENV=production EROS_CONTAINER_MODE=1
CMD ["node", "scripts/ops/solana-supervisor.mjs", "run", "/etc/secrets/solana-supervisor.json"]

# Always-on Monad testnet market supervisor (publisher, keeper, maker). Render Background Worker.
# The persistent disk is mounted at /app/tmp. Secrets come from Render secret files at runtime;
# see docs/integration/RENDER_WORKER.md. Never bake keys, RPC URLs or journals into the image.
FROM oven/bun:1.3.13-debian AS bun
# `cast` for the native perp keeper (scripts/native-market); same Foundry release the repo pins.
FROM ghcr.io/foundry-rs/foundry:v1.8.3 AS foundry

FROM node:24.21.0-bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tar && rm -rf /var/lib/apt/lists/*
COPY --from=bun /usr/local/bin/bun /usr/local/bin/bun
COPY --from=foundry /usr/local/bin/cast /usr/local/bin/cast
WORKDIR /app

# Build local file dependencies before installing EVM services.
COPY solana/clients solana/clients
COPY packages/chain packages/chain
COPY packages/solana-tx packages/solana-tx
RUN npm ci --prefix solana/clients --ignore-scripts --no-audit --no-fund \
 && npm run build --prefix solana/clients \
 && npm ci --prefix packages/chain --ignore-scripts --no-audit --no-fund \
 && npm run build --prefix packages/chain \
 && npm ci --prefix packages/solana-tx --ignore-scripts --no-audit --no-fund \
 && npm run build --prefix packages/solana-tx

# Dependencies first for layer caching: pricefeed (Node 24, node:sqlite), oracle workspace
# (market-ops for the keeper, run by Bun) and viem for the maker.
COPY oracle/packages oracle/packages
COPY packages/pricefeed/package.json packages/pricefeed/package-lock.json packages/pricefeed/
RUN cd packages/pricefeed && npm ci --no-audit --no-fund
COPY oracle/package.json oracle/bun.lock oracle/
COPY oracle/services oracle/services
COPY oracle/e2e/package.json oracle/e2e/
COPY oracle/workflows/listen/package.json oracle/workflows/listen/
RUN cd oracle && bun install --frozen-lockfile --ignore-scripts
# The maker resolves viem through frontend/; install only that package at the lockfile's version.
RUN mkdir -p /opt/viem frontend && cd /opt/viem && npm init -y >/dev/null \
 && npm install --no-audit --no-fund --ignore-scripts --save-exact viem@2.57.2 \
 && mv node_modules /app/frontend/node_modules

COPY . .
RUN cd packages/pricefeed && npm run build
# The disk mounts here; the image must hold no private state, and /tmp/ must stay ignored.
RUN test ! -e tmp && mkdir -p tmp && grep -qx '/tmp/' .gitignore

ENV NODE_ENV=production EROS_CONTAINER_MODE=1
# No inbound ports: the supervisor polls the frontend's activity route.
CMD ["node", "scripts/ops/render-entrypoint.mjs"]
