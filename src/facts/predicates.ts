import type { GraphDeclaredValue, GraphTypeDeclaration } from '../overlay/overlay-type-declarations.js'

export type MicroSBOMTermSort = 'word' | 'workspace' | 'group' | 'dependency'

/** A sort of term a predicate's column takes (§0); a list of two or more is a column taking any of them. */
export type MicroSBOMSort = MicroSBOMTermSort | readonly MicroSBOMTermSort[]

/** A predicate's signature (§8): the sorts of its term columns, then the type of its one value column as `value`, or of each as `values`; `written: false` keeps its facts out of the text. */
export type MicroSBOMPredicateDeclaration = {
  readonly context: readonly MicroSBOMSort[]
  readonly written?: false
} & (
  | { readonly value?: GraphTypeDeclaration; readonly values?: never }
  | { readonly value?: never; readonly values: readonly GraphTypeDeclaration[] }
)

/** A named type (§8), which value types name as `{ type: 'ref', name, value }`. */
export type MicroSBOMNamedTypeDeclaration = { readonly value: GraphTypeDeclaration }

export type MicroSBOMDeclarations = {
  readonly [name: string]: MicroSBOMPredicateDeclaration | MicroSBOMNamedTypeDeclaration
}

/** Of `R`, the predicates' names. */
export type MicroSBOMPredicateName<R> = {
  [N in keyof R]: R[N] extends { readonly context: readonly MicroSBOMSort[] } ? N : never
}[keyof R] &
  string

export type MicroSBOMContextOf<R, N extends keyof R> = R[N] extends { readonly context: infer C } ? C : never

/** A statement's values: one of each value column's declared type. */
export type MicroSBOMValueArguments<R, N extends keyof R> = R[N] extends { readonly values: infer V extends readonly unknown[] }
  ? { -readonly [K in keyof V]: GraphDeclaredValue<V[K]> }
  : R[N] extends { readonly value: infer T }
    ? [value: GraphDeclaredValue<T>]
    : []

/** `declarations`, their literal types kept for a builder; the engine checks them when a builder takes them. */
export function defineMicroSBOMPredicates<const R extends MicroSBOMDeclarations>(declarations: R): R {
  return declarations
}

const LOCATION = {
  type: 'ref',
  name: 'location',
  value: {
    type: 'object',
    properties: {
      file: { type: 'string' },
      start: { type: 'natural' },
      end: { type: 'natural' },
      text: { type: 'string' },
    },
    required: ['file'],
  },
} as const

const GENERATED_BY = {
  type: 'ref',
  name: 'generatedBy',
  value: {
    type: 'object',
    properties: { name: { type: 'string' }, version: { type: 'string' } },
    required: ['name'],
  },
} as const

/** MicroSBOM's own predicates (§8), which every reader knows. */
export const MICRO_SBOM_PREDICATE_DECLARATIONS = defineMicroSBOMPredicates({
  generatedBy: { context: [], value: GENERATED_BY },
  environment: { context: ['workspace'], value: { type: 'map', values: { type: 'string' } } },
  definedAt: { context: ['workspace', 'word'], value: LOCATION },
  declaredAt: { context: ['workspace', 'word', 'dependency'], value: LOCATION },
  writtenAt: { context: ['workspace', 'word', 'dependency'], value: LOCATION },
})

export type MicroSBOMGeneratedBy = GraphDeclaredValue<typeof GENERATED_BY>

export type MicroSBOMLocation = GraphDeclaredValue<typeof LOCATION>
