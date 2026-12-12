import { describe, expect, it } from 'vitest'

import { sameGraphValueType } from '../../src/graph/graph-spec.js'
import { isGraphSharedSpec } from '../../src/overlay/overlay-registry.js'
import { CORPUS_REGISTRIES } from './test-corpus.js'
import { GENERATED_REGISTRY } from './test-generated-values.js'

import type { GraphOverlayDeclaration } from '../../src/overlay/overlay-registry.js'

function shape(spec: GraphOverlayDeclaration<unknown> | undefined) {
  if (!spec) {
    return undefined
  }
  return isGraphSharedSpec(spec) ? { shared: true } : { subject: spec.subject, repeatable: spec.repeatable, written: spec.written ?? true }
}

describe('the corpus test registry', () => {
  // The generator writes values of GENERATED_REGISTRY; both runners read them with the corpus set.
  it('declares what GENERATED_REGISTRY declares', () => {
    const corpus: Readonly<Record<string, GraphOverlayDeclaration<unknown>>> = CORPUS_REGISTRIES.test
    const generated: Readonly<Record<string, GraphOverlayDeclaration<unknown>>> = GENERATED_REGISTRY
    expect(Object.keys(corpus).sort()).toEqual(Object.keys(generated).sort())
    for (const [name, spec] of Object.entries(generated)) {
      const other = corpus[name]
      expect(shape(other), name).toEqual(shape(spec))
      expect(other !== undefined && sameGraphValueType(other.value, spec.value), name).toBe(true)
    }
  })
})
