// Every GraphQL query the frontend and services send to the indexer, extracted automatically (CP11 "query
// compatibility"): the SDK's exported INDEXER_QUERIES, plus every query literal found in the consuming source trees,
// with same-file `${CONSTANT}` interpolations resolved. An unresolvable interpolation fails the extraction.
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'
import { parse, type DocumentNode, type OperationDefinitionNode } from 'graphql'
import { ROOT } from '../../src/schema.ts'
import { INDEXER_QUERIES } from '../../../../oracle/packages/oracle-sdk/src/indexer.ts'

/** Source trees whose code queries the indexer (tests and node_modules excluded). */
export const CONSUMERS = ['frontend/src', 'oracle/packages/oracle-sdk/src', 'oracle/services', 'packages', 'scripts', 'services']

export type ExtractedQuery = { name: string; source: string; text: string; document: DocumentNode }

function files(dir: string, out: string[] = []): string[] {
  let names: string[]
  try { names = readdirSync(dir) } catch { return out }
  for (const n of names) {
    if (n === 'node_modules' || n === 'dist' || n === 'out' || n === 'test' || n === 'tests' || n.startsWith('.')) continue
    const p = join(dir, n)
    if (statSync(p).isDirectory()) files(p, out)
    else if (/\.(ts|tsx|mjs|js)$/.test(n) && !/\.test\./.test(n) && !/\.d\.ts$/.test(n)) out.push(p)
  }
  return out
}

const LITERAL = /(`(?:[^`\\]|\\.)*`|"(?:[^"\\\n]|\\.)*")/g
const CONSTANT = (name: string) => new RegExp(`(?:const|let)\\s+${name}\\s*=\\s*(\`(?:[^\`\\\\]|\\\\.)*\`|"(?:[^"\\\\\\n]|\\\\.)*")`)

function unquote(lit: string): string {
  return lit[0] === '"' ? JSON.parse(lit) as string : lit.slice(1, -1)
}

function resolve(text: string, file: string, src: string): string {
  return text.replace(/\$\{\s*([A-Za-z_]\w*)\s*\}/g, (_, name: string) => {
    const m = CONSTANT(name).exec(src)
    if (!m) throw new Error(`${file}: cannot resolve \${${name}} in an indexer query`)
    return resolve(unquote(m[1]!), file, src)
  })
}

/** Query literals start with the `query` keyword and select at least one root field of `roots`. */
export function extractFromSources(roots: ReadonlySet<string>): ExtractedQuery[] {
  const out: ExtractedQuery[] = []
  for (const dir of CONSUMERS) {
    for (const file of files(ROOT + dir)) {
      const src = readFileSync(file, 'utf8')
      if (!/\bquery\s*[\w(${]/.test(src)) continue
      for (const [lit] of src.matchAll(LITERAL)) {
        const body = unquote(lit!).trim()
        if (!/^query\b/.test(body)) continue
        const text = resolve(body, relative(ROOT, file), src)
        let document: DocumentNode
        try { document = parse(text) } catch { continue } // not GraphQL (e.g. an SQL string)
        const op = document.definitions.find((d): d is OperationDefinitionNode => d.kind === 'OperationDefinition')
        const fields = op?.selectionSet.selections.flatMap((s) => (s.kind === 'Field' ? [s.name.value] : [])) ?? []
        if (!fields.some((f) => roots.has(f))) continue
        out.push({ name: `${relative(ROOT, file)}#${out.length}`, source: relative(ROOT, file), text, document })
      }
    }
  }
  return out
}

export function sdkQueries(): ExtractedQuery[] {
  return Object.entries(INDEXER_QUERIES).map(([name, text]) => ({ name: `oracle-sdk:${name}`, source: 'oracle-sdk', text, document: parse(text) }))
}

/** All consumer queries, the SDK's by name and every literal found in source, de-duplicated by text. */
export function allQueries(roots: ReadonlySet<string>): ExtractedQuery[] {
  const seen = new Set<string>()
  return [...sdkQueries(), ...extractFromSources(roots)].filter((q) => {
    const key = q.text.replace(/\s+/g, ' ')
    if (seen.has(key)) return false
    seen.add(key)
    return true
  })
}
