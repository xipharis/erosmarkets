import { closeSync, existsSync, fsyncSync, mkdirSync, openSync, readFileSync, renameSync, truncateSync, writeFileSync } from 'node:fs'
import { dirname } from 'node:path'
import { assertPrivatePath } from '@eros/solana-tx'

/** Fsynced JSON lines, owned by the service process lock. Commit before advancing the scanner. */
export class SolanaServiceStore<T> {
  private values: Record<string, T> = Object.create(null)
  constructor(readonly path: string, readonly scope: string) {
    mkdirSync(dirname(path), { recursive: true, mode: 0o700 })
    assertPrivatePath(dirname(path), { dir: true })
    if (!existsSync(path)) { this.compact(); return }
    assertPrivatePath(path, { dir: false })
    const raw = readFileSync(path, 'utf8')
    // Upgrade the CP10 snapshot once; later writes append only the changed key.
    let legacy
    try { legacy = JSON.parse(raw) } catch {}
    if (legacy?.version === 1) {
      this.restore(legacy, 1); this.compact(); return
    }
    const end = raw.lastIndexOf('\n') + 1
    const lines = raw.slice(0, end).split('\n').filter(Boolean)
    this.restore(JSON.parse(lines.shift() ?? '{}'), 2)
    for (const line of lines) {
      const entry = JSON.parse(line)
      if (typeof entry.id !== 'string') throw new Error('Solana service journal corruption')
      if ('value' in entry) this.values[entry.id] = entry.value
      else delete this.values[entry.id]
    }
    // An interrupted append has no committed newline and is replayed by the scanner.
    if (end !== raw.length) { truncateSync(path, Buffer.byteLength(raw.slice(0, end))); this.sync(path) }
  }
  private restore(saved: { version: number; scope: string; values: Record<string, T> }, version: number) {
    if (saved.version !== version || saved.scope !== this.scope || !saved.values || typeof saved.values !== 'object' || Array.isArray(saved.values)) throw new Error('Solana service journal scope mismatch or corruption')
    this.values = Object.assign(Object.create(null), saved.values)
  }
  private sync(path: string) {
    const fd = openSync(path, 'r')
    try { fsyncSync(fd) } finally { closeSync(fd) }
  }
  get(id: string): T | undefined { return this.values[id] }
  entries(): [string, T][] { return Object.entries(this.values) }
  private append(entry: { id: string; value?: T }) {
    assertPrivatePath(this.path, { dir: false })
    const fd = openSync(this.path, 'a')
    try { writeFileSync(fd, JSON.stringify(entry, (_key, item) => typeof item === 'bigint' ? String(item) : item) + '\n'); fsyncSync(fd) } finally { closeSync(fd) }
  }
  set(id: string, value: T) { this.append({ id, value }); this.values[id] = value }
  delete(id: string) {
    if (!(id in this.values)) return
    this.append({ id }); delete this.values[id]
  }
  /** Initialize or migrate the snapshot once; ordinary updates only append. */
  private compact() {
    const temporary = `${this.path}.${process.pid}.tmp`
    const fd = openSync(temporary, 'w', 0o600)
    try { writeFileSync(fd, JSON.stringify({ version: 2, scope: this.scope, values: this.values }, (_key, item) => typeof item === 'bigint' ? String(item) : item) + '\n'); fsyncSync(fd) } finally { closeSync(fd) }
    renameSync(temporary, this.path)
    this.sync(dirname(this.path))
  }
}
