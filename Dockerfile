# The Solana market-ops supervisor (scripts/ops/solana-supervisor.mjs): docker build .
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
