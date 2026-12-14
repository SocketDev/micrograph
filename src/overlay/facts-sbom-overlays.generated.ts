// Generated from facts-sbom-overlays.json by `pnpm run generate`.

import { graphRegistryDeclaration, graphTypeDeclaration } from './overlay-type-declarations.js'

import type { GraphDeclaredValue, GraphRegistryValues } from './overlay-type-declarations.js'

const FACTS_SBOM_GENERATED_BY = graphTypeDeclaration({
  type: 'object',
  properties: {
    name: { type: 'string' },
    version: { type: 'string' },
  },
  required: ['name'],
})

export type FactsSBOMGeneratedBy = GraphDeclaredValue<typeof FACTS_SBOM_GENERATED_BY>

const FACTS_SBOM_LOCATION = graphTypeDeclaration({
  type: 'object',
  properties: {
    file: { type: 'string' },
    start: { type: 'natural' },
    end: { type: 'natural' },
    text: { type: 'string' },
  },
  required: ['file'],
})

// `file` is relative to the producer's input.
export type FactsSBOMLocation = GraphDeclaredValue<typeof FACTS_SBOM_LOCATION>

export const FACTS_SBOM_OVERLAY_DECLARATIONS = graphRegistryDeclaration({
  producer: {
    subject: 'producer',
    repeatable: false,
    written: true,
    value: { type: 'ref', name: 'generatedBy', value: FACTS_SBOM_GENERATED_BY },
  },
  environment: {
    subject: 'workspace',
    repeatable: false,
    written: true,
    value: { type: 'map', values: { type: 'string' } },
  },
  definedAt: {
    subject: 'member',
    repeatable: true,
    written: true,
    value: { type: 'ref', name: 'location', value: FACTS_SBOM_LOCATION },
  },
  declarations: {
    subject: 'memberDependency',
    repeatable: true,
    written: true,
    value: { type: 'ref', name: 'location', value: FACTS_SBOM_LOCATION },
  },
  writtenAt: {
    subject: 'memberDependency',
    repeatable: true,
    written: true,
    value: { type: 'ref', name: 'location', value: FACTS_SBOM_LOCATION },
  },
})

export type FactsSBOMOverlayValues = GraphRegistryValues<typeof FACTS_SBOM_OVERLAY_DECLARATIONS>
