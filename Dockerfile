# One service image, with separate EVM and Solana supervisor configurations.
# Private keys, provider credentials and journals are runtime mounts only.
FROM --platform=linux/amd64 oven/bun:1.3.13-debian@sha256:550178b0d9fefc73c8758eb1ee9bb7eff90747ba1008d80a5bb76695b3fd9265 AS bun
# Retained solely for the selectable EVM native-market service until CP15.
FROM --platform=linux/amd64 ghcr.io/foundry-rs/foundry:v1.8.3@sha256:3c903c1f8a4be9b11bf067a15e63589896d2446b775bb7da7466a7346179220c AS foundry

FROM --platform=linux/amd64 node:24.21.0-bookworm-slim@sha256:51b1100cc2a83d370c6a60952e3f2989c8a43159d0e38586e090f3b3326efefd AS solana-cli
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl bzip2 \
 && rm -rf /var/lib/apt/lists/*
# Official Agave 4.1.2 linux-x86_64 release and its published asset SHA-256.
# https://github.com/anza-xyz/agave/releases/tag/v4.1.2
RUN curl -fL --retry 3 https://github.com/anza-xyz/agave/releases/download/v4.1.2/solana-release-x86_64-unknown-linux-gnu.tar.bz2 -o /tmp/solana.tar.bz2 \
 && echo "5991d027a686eb419a709a479178b33eb83501e8a2bfbf599a81a286bfcbf770  /tmp/solana.tar.bz2" | sha256sum -c - \
 && tar -xjf /tmp/solana.tar.bz2 -C /opt \
 && rm /tmp/solana.tar.bz2

FROM --platform=linux/amd64 node:24.21.0-bookworm-slim@sha256:51b1100cc2a83d370c6a60952e3f2989c8a43159d0e38586e090f3b3326efefd
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tar libssl3 libudev1 \
 && rm -rf /var/lib/apt/lists/*
COPY --from=bun /usr/local/bin/bun /usr/local/bin/bun
COPY --from=solana-cli /opt/solana-release/bin/solana /usr/local/bin/solana
COPY --from=foundry /usr/local/bin/cast /usr/local/bin/cast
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
 && solana --version | grep '4.1.2' \
 && cast --version | grep '1.8.3'
RUN test ! -e tmp && mkdir -p tmp && grep -qx '/tmp/' .gitignore

ENV NODE_ENV=production EROS_CONTAINER_MODE=1
CMD ["node", "scripts/ops/render-entrypoint.mjs"]
