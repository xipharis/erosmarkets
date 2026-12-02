import { randomUUID } from 'node:crypto'
import { closeSync, existsSync, lstatSync, openSync } from 'node:fs'
import { hostname } from 'node:os'
import { DatabaseSync } from 'node:sqlite'

/** A dead same-host PID may be recovered atomically; a live or foreign writer is never evicted. */
export function serviceLock(path: string) {
  if (!existsSync(path)) { try { closeSync(openSync(path, 'wx', 0o600)) } catch (e) { if ((e as NodeJS.ErrnoException).code !== 'EEXIST') throw e } }
  const file = lstatSync(path)
  if (!file.isFile() || file.isSymbolicLink() || (file.mode & 0o077) !== 0 || file.uid !== process.getuid?.()) throw new Error('Unsafe service lock file')
  const db = new DatabaseSync(path, { timeout: 1_000 }), token = randomUUID()
  try {
    db.exec('PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS owner(id INTEGER PRIMARY KEY CHECK(id=1), token TEXT, pid INTEGER, host TEXT) STRICT; BEGIN IMMEDIATE;')
    const previous = db.prepare('SELECT token,pid,host FROM owner WHERE id=1').get() as { token: string | null; pid: number; host: string } | undefined
    if (previous?.token) {
      if (previous.host !== hostname() || !Number.isSafeInteger(previous.pid) || previous.pid <= 0) throw new Error('Foreign or invalid service lock requires operator reconciliation')
      let alive = true
      try { process.kill(previous.pid, 0) } catch (error) { if ((error as NodeJS.ErrnoException).code === 'ESRCH') alive = false; else throw error }
      if (alive) throw new Error('Solana service already has a live writer')
    }
    db.prepare('INSERT INTO owner VALUES(1,?,?,?) ON CONFLICT(id) DO UPDATE SET token=excluded.token,pid=excluded.pid,host=excluded.host').run(token, process.pid, hostname())
    db.exec('COMMIT')
    return () => { db.prepare('UPDATE owner SET token=NULL,pid=NULL,host=NULL WHERE token=?').run(token); db.close() }
  } catch (error) { try { db.exec('ROLLBACK') } catch {} db.close(); throw error }
}
