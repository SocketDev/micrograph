import { readFileSync } from 'node:fs'

import specJson from '../../src/format/micro-sbom-spec.json' with { type: 'json' }
import { compiledSpec } from './test-spec-source.js'

import type { GraphSpec } from '../../src/graph/graph-spec.js'
import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { nodeListOf } from './test-record-list.js'
import { fieldsAt } from './test-walk-reference.js'
import { RECORD_EXAMPLE } from './test-record-example.js'

export const FAILUREACCESS = 'pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar'

/** `why` of failureaccess 1.0.2 in RS §10's example, k 3, with its total, by source. */
export const FAILUREACCESS_WHY = [{ package: 1, source: 15, chains: [[12, 5], [12, 6, 0], [14, 5], [14, 6, 2]], paths: [1, 3], total: 2 }]

/** The first JSON block of `file`'s §10. */
export function example(file: string): string {
  const text = readFileSync(new URL(`../../docs/${file}`, import.meta.url), 'utf8')
  const [, block] = /```json\n(.*?)```/s.exec(text.slice(text.indexOf('## 10. Example'))) ?? []
  return block ?? ''
}

/** §10's node records as a record list (`test-record-list.ts`). */
export function exampleDoc(): Record<string, unknown>[] {
  return nodeListOf(MICRO_SBOM_SPEC, JSON.parse(RECORD_EXAMPLE))
}

export function microSBOMSpecWithout(field: 'uses' | 'unreached' | 'workspace' | 'reads'): GraphSpec {
  const json = structuredClone(specJson)
  Reflect.deleteProperty(json.domain, field)
  return compiledSpec(json)
}

export function microSBOMSpecReadingDirect(): GraphSpec {
  return compiledSpec({
    ...specJson,
    subjects: { ...specJson.subjects, directDependency: [...specJson.subjects.group, { slot: 'direct' }] },
    lifts: [...specJson.lifts, { from: 'directDependency', to: 'group', form: 'end' }],
    domain: { ...specJson.domain, reads: 'directDependency' },
  })
}

/**
 * MicroSBOM as a later grammar may extend it (§9): a `service` kind of its own
 * block, which producers name and which names packages, and a `note` on a package.
 */
export function microSBOMSpecExtended(): GraphSpec {
  const blocks = [...specJson.blocks]
  blocks.splice(blocks.findIndex(({ kind }) => kind === 'package') + 1, 0, { kind: 'service', key: 's' })
  return compiledSpec({
    ...specJson,
    blocks,
    kinds: [
      ...specJson.kinds.map(kind =>
        kind.name === 'producer'
          ? {
              ...kind,
              slots: [...kind.slots, { role: 'services', arity: 'set', target: 'service' }],
              keys: { ...kind.keys, services: 'v' },
            }
          : kind.name === 'package'
            ? { ...kind, identity: [...kind.identity, { name: 'note', type: 'string', optional: true }], keys: { ...kind.keys, note: 'x' } }
            : kind,
      ),
      {
        name: 'service',
        identity: [{ name: 'name', type: 'string' }],
        slots: [{ role: 'packages', arity: 'set', target: 'package' }],
        keys: { name: 'n', packages: 'k' },
      },
    ],
  })
}

export function dependenciesOf(doc: readonly unknown[]): Map<number, number[]> {
  const named = new Map<number, number[]>()
  for (const at of doc.keys()) {
    const fields = fieldsAt(doc, at)
    if (fields['type'] === 'dependency' && typeof fields['package'] === 'number') {
      named.set(fields['package'], [...(named.get(fields['package']) ?? []), at])
    }
  }
  return named
}
