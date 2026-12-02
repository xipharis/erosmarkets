#!/usr/bin/env bash
# Local Solana native market operations. Run with --help for roles, manifest and commands.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
pkg="$root/packages/pricefeed"
exec "$pkg/node_modules/.bin/node" "$pkg/dist/scripts/native-spot/solana-ops.js" "$@"
