// Generated from scripts/host-build/host-facts.json; regenerate it rather than edit it.
import { MicroSBOMBuilder } from '@socketsecurity/micrograph/fact-builder'
import {
  MICRO_SBOM_DECLARATIONS,
  MicroSBOMScope,
  MicroSBOMStatements,
  microSBOMQueriesOf,
} from '@socketsecurity/micrograph/micro-sbom-facts'

import type { MicroSBOMDeclarations, MicroSBOMSubjectFor } from '@socketsecurity/micrograph/fact-builder'
import type {
  FactBoundSort,
  FactDeclared,
  FactDeclaredValue,
  FactSlot,
  FactUnion,
  FactValue,
  FactValueSlot,
  FactVar,
  FactWordSlot,
} from '@socketsecurity/micrograph/fact-query'
import type { MicroSBOMQueries } from '@socketsecurity/micrograph/micro-sbom-facts'

export const DECLARATIONS = {
  "example.scope": {"context":["workspace","word","group","dependency"],"value":{"type":"enum","values":["build","development","optional","provided","runtime","test"]}},
  "example.registry": {"context":["word"],"value":{"type":"string"}},
  "example.advisory": {"context":["word"],"value":{"type":"object","properties":{"id":{"type":"string"},"severity":{"type":"enum","values":["critical","high","low","medium"]},"summary":{"type":"string"}},"required":["id","severity","summary"]}},
  "example.profile": {"context":["workspace","word","group"],"value":{"type":"string"}},
} as const satisfies MicroSBOMDeclarations

/** A `match`'s patterns over MicroSBOM's predicates and these. */
export class Scope extends MicroSBOMScope {
  readonly example = {
    /** `example.scope(workspace, word, group, dependency, value)`, stated. */
    scope: <E4 = FactDeclared<typeof DECLARATIONS, 'example.scope', 0>>(workspace?: FactSlot<'workspace'>, word?: FactWordSlot, group?: FactSlot<'group'>, dependency?: FactSlot<'dependency'>, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.scope', 0>, E4>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'group'>, FactVar<'dependency'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.scope', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.scope', [this.term('workspace', workspace), this.word(word), this.term('group', group), this.term('dependency', dependency), this.value<FactDeclared<typeof DECLARATIONS, 'example.scope', 0>>(value)] as const),
    /** `example.registry(word, value)`, stated. */
    registry: <E1 = FactDeclared<typeof DECLARATIONS, 'example.registry', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.registry', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.registry', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.registry', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.registry', 0>>(value)] as const),
    /** `example.advisory(word, value)`, stated. */
    advisory: <E1 = FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.advisory', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>>(value)] as const),
    /** `example.profile(workspace, word, group, value)`, stated. */
    profile: <E3 = FactDeclared<typeof DECLARATIONS, 'example.profile', 0>>(workspace?: FactSlot<'workspace'>, word?: FactWordSlot, group?: FactSlot<'group'>, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.profile', 0>, E3>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'group'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.profile', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.profile', [this.term('workspace', workspace), this.word(word), this.term('group', group), this.value<FactDeclared<typeof DECLARATIONS, 'example.profile', 0>>(value)] as const),
  }
}

/** Statements of MicroSBOM's predicates and these. */
export class Statements extends MicroSBOMStatements {
  readonly example = {
    scope: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.scope']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.scope', 0>): void => this.stated('example.scope', subject, [value]),
    registry: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.registry']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.registry', 0>): void => this.stated('example.registry', subject, [value]),
    advisory: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.advisory']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.advisory', 0>): void => this.stated('example.advisory', subject, [value]),
    profile: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.profile']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.profile', 0>): void => this.stated('example.profile', subject, [value]),
  }
}

export function queries(): MicroSBOMQueries<Scope> {
  return microSBOMQueriesOf((recording) => new Scope(recording))
}

export function builder(): MicroSBOMBuilder<Statements> {
  return new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, DECLARATIONS, (state) => new Statements(state))
}
