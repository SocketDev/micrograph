// Generated from test/helpers/example-facts.json; regenerate it rather than edit it.
import { MicroSBOMBuilder } from '@socketsecurity/micrograph/fact-builder'
import {
  MICRO_SBOM_DECLARATIONS,
  MicroSBOMScope,
  MicroSBOMStatements,
  microSBOMQueriesOf,
} from '@socketsecurity/micrograph/micro-sbom-facts'

import type { MicroSBOMDeclarations, MicroSBOMSubjectFor } from '@socketsecurity/micrograph/fact-builder'
import type {
  FactClosureOptions,
  FactDeclared,
  FactDeclaredValue,
  FactSlot,
  FactValue,
  FactValueSlot,
  FactVar,
  FactWordSlot,
} from '@socketsecurity/micrograph/fact-query'
import type { MicroSBOMQueries } from '@socketsecurity/micrograph/micro-sbom-facts'

export const DECLARATIONS = {
  "example.scope": {"context":["workspace","word","group","dependency"],"value":{"type":"enum","values":["runtime","test"]}},
  "example.registry": {"context":["word"],"value":{"type":"string"}},
  "example.hidden": {"context":["word"],"value":{"type":"string"},"written":false},
  "example.pair": {"context":["word","word"],"values":[{"type":"string"},{"type":"natural"}]},
  "example.node": {"context":["workspace",["dependency","group"]]},
  "example.uses": {"context":["dependency","dependency"]},
  "example.tier": {"context":["word"],"value":{"type":"enum","values":["gold"]}},
  "example.count": {"context":["word"],"value":{"type":"natural"}},
  "advisory": {"value":{"type":"object","properties":{"id":{"type":"string"},"severity":{"type":"enum","values":["high","low"]}},"required":["id"]}},
  "example.advisory": {"context":["word"],"value":{"type":"ref","name":"advisory","value":{"type":"object","properties":{"id":{"type":"string"},"severity":{"type":"enum","values":["high","low"]}},"required":["id"]}}},
} as const satisfies MicroSBOMDeclarations

/** A `match`'s patterns over MicroSBOM's predicates and these. */
export class Scope extends MicroSBOMScope {
  override get closure() {
    return {
      ...super.closure,
      example: {
        uses: (from?: FactSlot<'dependency'>, to?: FactSlot<'dependency'>, options: FactClosureOptions = {}): readonly [FactVar<'dependency'>, FactVar<'dependency'>] =>
          this.closed('example.uses', [this.term<'dependency'>(from), this.term<'dependency'>(to)] as const, options),
      },
    }
  }

  readonly example = {
    /** `example.scope(workspace, word, group, dependency, value)`, stated. */
    scope: <E4 = FactDeclared<typeof DECLARATIONS, 'example.scope', 0>>(workspace?: FactSlot<'workspace'>, word?: FactWordSlot, group?: FactSlot<'group'>, dependency?: FactSlot<'dependency'>, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.scope', 0>, E4>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'group'>, FactVar<'dependency'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.scope', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.scope', [this.term<'workspace'>(workspace), this.word(word), this.term<'group'>(group), this.term<'dependency'>(dependency), this.value<FactDeclared<typeof DECLARATIONS, 'example.scope', 0>>(value)] as const),
    /** `example.registry(word, value)`, stated. */
    registry: <E1 = FactDeclared<typeof DECLARATIONS, 'example.registry', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.registry', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.registry', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.registry', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.registry', 0>>(value)] as const),
    /** `example.hidden(word, value)`, stated. */
    hidden: <E1 = FactDeclared<typeof DECLARATIONS, 'example.hidden', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.hidden', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.hidden', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.hidden', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.hidden', 0>>(value)] as const),
    /** `example.pair(word, word2, value, value2)`, stated. */
    pair: <E2 = FactDeclared<typeof DECLARATIONS, 'example.pair', 0>, E3 = FactDeclared<typeof DECLARATIONS, 'example.pair', 1>>(word?: FactWordSlot, word2?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.pair', 0>, E2>, value2?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.pair', 1>, E3>): readonly [FactVar<'word'>, FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.pair', 0>>>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.pair', 1>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.pair', [this.word(word), this.word(word2), this.value<FactDeclared<typeof DECLARATIONS, 'example.pair', 0>>(value), this.value<FactDeclared<typeof DECLARATIONS, 'example.pair', 1>>(value2)] as const),
    /** `example.node(workspace, dependencyOrGroup)`, stated. */
    node: (workspace?: FactSlot<'workspace'>, dependencyOrGroup?: FactSlot<'node'>): readonly [FactVar<'workspace'>, FactVar<'node'>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.node', [this.term<'workspace'>(workspace), this.term<'node'>(dependencyOrGroup)] as const),
    /** `example.uses(dependency, dependency2)`, stated. */
    uses: (dependency?: FactSlot<'dependency'>, dependency2?: FactSlot<'dependency'>): readonly [FactVar<'dependency'>, FactVar<'dependency'>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.uses', [this.term<'dependency'>(dependency), this.term<'dependency'>(dependency2)] as const),
    /** `example.tier(word, value)`, stated. */
    tier: <E1 = FactDeclared<typeof DECLARATIONS, 'example.tier', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.tier', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.tier', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.tier', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.tier', 0>>(value)] as const),
    /** `example.count(word, value)`, stated. */
    count: <E1 = FactDeclared<typeof DECLARATIONS, 'example.count', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.count', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.count', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.count', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.count', 0>>(value)] as const),
    /** `example.advisory(word, value)`, stated. */
    advisory: <E1 = FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.advisory', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>>(value)] as const),
  }
}

/** Statements of MicroSBOM's predicates and these. */
export class Statements extends MicroSBOMStatements {
  readonly example = {
    scope: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.scope']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.scope', 0>): void => this.stated('example.scope', subject, [value]),
    registry: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.registry']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.registry', 0>): void => this.stated('example.registry', subject, [value]),
    hidden: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.hidden']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.hidden', 0>): void => this.stated('example.hidden', subject, [value]),
    pair: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.pair']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.pair', 0>, value2: FactDeclaredValue<typeof DECLARATIONS, 'example.pair', 1>): void => this.stated('example.pair', subject, [value, value2]),
    node: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.node']['context']>): void => this.stated('example.node', subject, []),
    uses: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.uses']['context']>): void => this.stated('example.uses', subject, []),
    tier: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.tier']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.tier', 0>): void => this.stated('example.tier', subject, [value]),
    count: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.count']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.count', 0>): void => this.stated('example.count', subject, [value]),
    advisory: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.advisory']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.advisory', 0>): void => this.stated('example.advisory', subject, [value]),
  }
}

export function queries(): MicroSBOMQueries<Scope> {
  return microSBOMQueriesOf((recording) => new Scope(recording))
}

export function builder(): MicroSBOMBuilder<Statements> {
  return new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, DECLARATIONS, (state) => new Statements(state))
}
