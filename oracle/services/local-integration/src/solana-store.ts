import { closeSync, existsSync, fsyncSync, lstatSync, mkdirSync, openSync, readFileSync } from 'node:fs'
import { dirname } from 'node:path'
import { atomicJson } from './atomic-json.js'

/** Consumer state is committed before the shared event scanner advances its cursor. One service writer owns a file. */
export class SolanaServiceStore<T> {
  private values: Record<string, T>
  constructor(readonly path: string, readonly scope: string) {
    mkdirSync(dirname(path), { recursive: true, mode: 0o700 })
    const dir = lstatSync(dirname(path))
    if (!dir.isDirectory() || dir.isSymbolicLink() || (dir.mode & 0o077) !== 0 || dir.uid !== process.getuid?.()) throw new Error('Solana service state directory must be private')
    this.values = {}
    if (existsSync(path)) {
      const st = lstatSync(path)
      if (!st.isFile() || st.isSymbolicLink() || (st.mode & 0o077) !== 0 || st.uid !== process.getuid?.()) throw new Error('Solana service state file must be private')
      const saved = JSON.parse(readFileSync(path, 'utf8'))
      if (saved.version !== 1 || saved.scope !== scope || !saved.values || typeof saved.values !== 'object' || Array.isArray(saved.values)) throw new Error('Solana service journal scope mismatch or corruption')
      this.values = saved.values
    }
  }
  get(id: string): T | undefined { return this.values[id] }
  entries(): [string, T][] { return Object.entries(this.values) }
  set(id: string, value: T) {
    const next = { ...this.values, [id]: value }
    atomicJson(this.path, { version: 1, scope: this.scope, values: next })
    const fd = openSync(dirname(this.path), 'r')
    try { fsyncSync(fd) } finally { closeSync(fd) }
    this.values = next
  }
}
