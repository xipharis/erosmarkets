import assert from 'node:assert/strict';
import { test } from 'node:test';
import { assertLocalSolanaWrites } from '../src/solana.ts';

// Genesis hashes: Solana SDK ClusterType::get_genesis_hash (mainnet-beta, testnet, devnet); any other hash is a
// private validator. Owner decision 2026-12-06 (CP14): devnet writes are allowed only with the explicit flag.
const MAINNET = '5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d';
const TESTNET = '4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY';
const DEVNET = 'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG';
const PRIVATE = '7nRU1BBrz68UaHSAJ5iYUYWpuxippwEhNjjVJ1Z1ZJ4e';
const refused = /Public Solana spending requires separate owner approval/;
const allow = { EROS_ALLOW_DEVNET_WRITES: '1' };

test('a private loopback validator is writable with or without the devnet flag', () => {
  for (const env of [{}, allow]) for (const url of ['http://127.0.0.1:8899', 'http://localhost:18899', 'http://[::1]:8899'])
    assert.doesNotThrow(() => assertLocalSolanaWrites(url, PRIVATE, env));
});

test('a private genesis behind a public host is refused', () => {
  for (const env of [{}, allow]) assert.throws(() => assertLocalSolanaWrites('https://rpc.example.com', PRIVATE, env), refused);
});

test('devnet is refused without the flag, on a public host or a loopback proxy', () => {
  for (const env of [{}, { EROS_ALLOW_DEVNET_WRITES: '0' }, { EROS_ALLOW_DEVNET_WRITES: 'true' }, { EROS_ALLOW_DEVNET_WRITES: '' }])
    for (const url of ['https://api.devnet.solana.com', 'http://127.0.0.1:8899'])
      assert.throws(() => assertLocalSolanaWrites(url, DEVNET, env), refused);
});

test('devnet is writable with EROS_ALLOW_DEVNET_WRITES=1', () => {
  for (const url of ['https://api.devnet.solana.com', 'http://127.0.0.1:8899'])
    assert.doesNotThrow(() => assertLocalSolanaWrites(url, DEVNET, allow));
});

test('mainnet and testnet stay refused even with the devnet flag', () => {
  for (const genesis of [MAINNET, TESTNET]) for (const url of ['https://api.mainnet-beta.solana.com', 'http://127.0.0.1:8899'])
    assert.throws(() => assertLocalSolanaWrites(url, genesis, allow), refused);
});
