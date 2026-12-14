import { FACTS_SBOM_SPEC } from '../../src/format/document.js'
import { FACTS_SBOM_BUILT_INS } from '../../src/format/facts-sbom-built-ins.js'
import { graphKeyedRecord } from '../../src/overlay/overlay-declarations.js'
import { isGraphSharedSpec } from '../../src/overlay/overlay-registry.js'
import { canonicalJson, compareCodeUnits } from '../../src/util/canonical-json.js'

import type { GraphValueType } from '../../src/graph/graph-spec.js'
import type {
  GraphOverlayDeclaration,
  GraphOverlayRegistry,
} from '../../src/overlay/overlay-registry.js'

type Spelled = {
  readonly content: Readonly<Record<string, unknown>>
  readonly uses: readonly Spelled[]
  // Equal for equal declarations: the content, and each use's key.
  readonly key: string
  readonly level: number
}

// RS §8's declaration of an overlay or a named type, the types it names declared apart.
function spelled(
  name: string,
  head: Readonly<Record<string, unknown>>,
  type: GraphValueType,
): Spelled {
  const named = new Map<string, Spelled>()
  const json = (at: GraphValueType): unknown => {
    switch (at.type) {
      case 'ref':
      case 'shared':
        if (!named.has(at.name)) {
          named.set(at.name, spelled(at.name, at.type === 'shared' ? { shared: true } : {}, at.value))
        }
        return { ref: at.name }
      case 'enum':
        return { type: at.type, values: at.values }
      case 'hex':
        return { type: at.type, ...(at.bytes === undefined ? {} : { bytes: at.bytes }) }
      case 'map':
        return { type: at.type, values: json(at.values), ...(at.minItems === undefined ? {} : { minItems: at.minItems }) }
      case 'list':
        return { type: at.type, items: json(at.items), ...(at.minItems === undefined ? {} : { minItems: at.minItems }) }
      case 'union':
        return { type: at.type, alternatives: Object.fromEntries([...at.alternatives].map(([key, each]) => [key, json(each)])) }
      case 'object': {
        const required = [...new Set(at.required)].sort(compareCodeUnits)
        return {
          type: at.type,
          properties: Object.fromEntries([...at.properties].map(([key, each]) => [key, json(each)])),
          ...(required.length ? { required } : {}),
        }
      }
      default:
        return { type: at.type }
    }
  }
  const content = { name, ...head, value: json(type) }
  const uses = [...named.values()]
  return {
    content,
    uses,
    key: canonicalJson({ content, uses: uses.map(use => use.key).sort(compareCodeUnits) }),
    level: Math.max(-1, ...uses.map(use => use.level)) + 1,
  }
}

function declarationOf(name: string, spec: GraphOverlayDeclaration<unknown>): Spelled {
  return isGraphSharedSpec(spec)
    ? spelled(name, { shared: true }, spec.value)
    : spelled(name, { subject: spec.subject, ...(spec.repeatable ? { repeatable: true } : {}) }, spec.value)
}

export type ReferenceDeclarations = {
  // Canonical JSON under the block's keys, in block order.
  readonly lines: readonly string[]
  // The declaration a spot's records name, if its owner is declared.
  declarationOf(spot: string): number | undefined
}

/**
 * RS §3's declaration block for the registry's overlays `names`: each one not equal to the
 * built-in of its name, and the types they name; by level, then canonical JSON as written.
 */
export function referenceDeclarations(
  registry: GraphOverlayRegistry<Record<string, unknown>>,
  names: Iterable<string>,
): ReferenceDeclarations {
  const owners = new Map<string, Spelled>()
  for (const name of names) {
    const spec = registry[name]
    if (!spec) {
      throw new Error(`The registry has no overlay ${name}`)
    }
    const builtIn = FACTS_SBOM_BUILT_INS.get(name)
    const own = declarationOf(name, spec)
    if (!builtIn || declarationOf(name, builtIn).key !== own.key) {
      owners.set(name, own)
    }
  }
  const all = new Map<string, Spelled>()
  const pending = [...owners.values()]
  for (let next = pending.pop(); next; next = pending.pop()) {
    if (!all.has(next.key)) {
      all.set(next.key, next)
      pending.push(...next.uses)
      if (next.content['shared'] === true) {
        owners.set(String(next.content['name']), next)
      }
    }
  }
  const positions = new Map<string, number>()
  const lines: string[] = []
  const levels = Math.max(-1, ...[...all.values()].map(each => each.level))
  for (let level = 0; level <= levels; level++) {
    const ordered = [...all.values()]
      .filter(each => each.level === level)
      .map(each => {
        const uses = each.uses.map(use => positions.get(use.key) ?? Number.NaN).sort((x, y) => x - y)
        const record = { ...each.content, ...(uses.length ? { uses } : {}) }
        return { each, text: canonicalJson(graphKeyedRecord(FACTS_SBOM_SPEC.declarations, record)) }
      })
      .sort((x, y) => compareCodeUnits(x.text, y.text))
    for (const { each, text } of ordered) {
      positions.set(each.key, lines.length)
      lines.push(text)
    }
  }
  return {
    lines,
    declarationOf(spot) {
      const owner = owners.get(spot.split('/')[0] ?? spot)
      return owner && positions.get(owner.key)
    },
  }
}
