import { expect, test } from 'bun:test'
import { createHash, createPrivateKey, sign } from 'node:crypto'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'
import { getAddressDecoder, getAddressEncoder, address } from '@solana/kit'

test('oracle_cli_solana_sign_uses_cp07_payloads_and_never_emits_private_keys', () => {
  const dir = mkdtempSync(join(tmpdir(), 'eros-cp09-oracle-cli-'))
  try {
    // One CP07 panel vector proves the CLI wiring (oracle-sdk checks every CP07 vector),
    // plus the engine observation vector, which the oracle-sdk test does not sign.
    const vectors = JSON.parse(readFileSync(new URL('../../../../solana/programs/eros-oracle/vectors/signatures.json', import.meta.url), 'utf8')).vectors
      .filter((v: { purpose: string }) => v.purpose === 'panel')
    const engine = JSON.parse(readFileSync(new URL('../../../../solana/idl/eros_engine.json', import.meta.url), 'utf8'))
    const packet = JSON.parse(readFileSync(new URL('../../../../solana/tests/fixtures/openbook-devnet-book.json', import.meta.url), 'utf8')).valid_packet.hex
    // SD-08 domain and the independently hand-packed CP08 payload, outside the SDK codecs.
    const sha = (...parts: Uint8Array[]) => createHash('sha256').update(Buffer.concat(parts)).digest()
    const seed = sha(Buffer.from('eros-cp07-signature-fixture:panel'))
    const program = Uint8Array.from(getAddressEncoder().encode(address(engine.address)))
    const message = sha(sha(Buffer.from('eros:observation'), program, Buffer.from(vectors[0].cluster, 'hex'), Uint8Array.of(1, 0, 0, 0)), Buffer.from(packet, 'hex'))
    const privateKey = createPrivateKey({ key: Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), seed]), format: 'der', type: 'pkcs8' })
    vectors.push({ purpose: 'observation', seedPurpose: 'panel', public_key: vectors[0].public_key, program: Buffer.from(program).toString('hex'),
      cluster: vectors[0].cluster, payload: packet, message: message.toString('hex'), signature: sign(null, message, privateKey).toString('hex') })
    for (const v of vectors) {
      const seed = createHash('sha256').update(`eros-cp07-signature-fixture:${v.seedPurpose ?? v.purpose}`).digest()
      const keypair = [...seed, ...Buffer.from(v.public_key, 'hex')]
      const keyPath = join(dir, `${v.purpose}-keypair.json`)
      const input = join(dir, `${v.purpose}.json`)
      writeFileSync(keyPath, JSON.stringify(keypair), { mode: 0o600 })
      writeFileSync(input, JSON.stringify({ purpose: v.purpose, programAddress: getAddressDecoder().decode(Buffer.from(v.program, 'hex')),
        clusterTag: v.cluster, payload: v.payload }))
      const run = spawnSync(process.execPath, [new URL('../src/cli.ts', import.meta.url).pathname, 'solana-sign', '--input', input, '--keypair', keyPath], { encoding: 'utf8' })
      expect(run.status, run.stderr).toBe(0)
      const out = JSON.parse(run.stdout)
      expect(out.message).toBe(v.message)
      expect(out.signature).toBe(v.signature)
      expect(run.stdout).not.toContain(seed.toString('hex'))
      expect(run.stdout).not.toContain(JSON.stringify(keypair))
    }
  } finally { rmSync(dir, { recursive: true, force: true }) }
})

test('oracle_cli_solana_claim_renders_the_program_and_cluster_selector', () => {
  const dir = mkdtempSync(join(tmpdir(), 'eros-cp09-claim-cli-'))
  try {
    const idl = JSON.parse(readFileSync(new URL('../../../../solana/idl/eros_oracle.json', import.meta.url), 'utf8'))
    const vector = JSON.parse(readFileSync(new URL('../../../vectors/claim.json', import.meta.url), 'utf8')).vectors.find((v: { rendered: unknown; l1Url: string }) => v.rendered && !v.l1Url)
    const input = join(dir, 'claim.json')
    writeFileSync(input, JSON.stringify({ template: vector.template, fields: { ...vector.fields, oracle: idl.address, chainSelector: '16423721717087811551' } }))
    const run = spawnSync(process.execPath, [new URL('../src/cli.ts', import.meta.url).pathname, 'solana-claim', '--input', input], { encoding: 'utf8' })
    expect(run.status, run.stderr).toBe(0)
    expect(run.stdout).toContain(idl.address)
    expect(run.stdout).toContain('16423721717087811551')
  } finally { rmSync(dir, { recursive: true, force: true }) }
})
