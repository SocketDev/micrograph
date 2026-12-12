import specJson from '../../src/format/micro-sbom-spec.json' with { type: 'json' }
import { MICRO_SBOM_SPEC } from '../../src/format/document.js'
import { compileGraphSpec } from '../../src/graph/graph-spec.js'

import type { GraphSpec } from '../../src/graph/graph-spec.js'

const sources = new WeakMap<GraphSpec, string>([[MICRO_SBOM_SPEC, JSON.stringify(specJson)]])

export function compiledSpec(json: unknown): GraphSpec {
  const spec = compileGraphSpec(json)
  sources.set(spec, JSON.stringify(json))
  return spec
}

export function specSource(spec: GraphSpec): string {
  const source = sources.get(spec)
  if (source === undefined) {
    throw new Error(`No source kept for spec ${spec.name}`)
  }
  return source
}
