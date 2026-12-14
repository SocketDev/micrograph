// Generated from scripts/stress/stress-facts.json; regenerate it rather than edit it.
import { FactsSBOMBuilder } from '@socketsecurity/facts/fact-builder'
import {
  FACTS_SBOM_DECLARATIONS,
  FactsSBOMScope,
  FactsSBOMStatements,
  factsSBOMQueriesOf,
} from '@socketsecurity/facts/facts-sbom-facts'

import type { FactsSBOMDeclarations, FactsSBOMSubjectFor } from '@socketsecurity/facts/fact-builder'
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
} from '@socketsecurity/facts/fact-query'
import type { FactsSBOMQueries } from '@socketsecurity/facts/facts-sbom-facts'

export const DECLARATIONS = {
  "example.license": {"context":["word"],"value":{"type":"string"}},
  "example.stage": {"context":["workspace","word","group","dependency"],"value":{"type":"string"}},
  "example.repository": {"context":["word"],"value":{"type":"string"}},
  "example.digest": {"context":["word"],"value":{"type":"hex"}},
  "example.advisory": {"context":["word"],"value":{"type":"object","properties":{"id":{"type":"string"},"severity":{"type":"enum","values":["low","medium","high","critical"]},"score":{"type":"natural"}},"required":["id","severity","score"]}},
  "mavenScope": {"value":{"type":"enum","values":["compile","provided","runtime","test","system"]}},
  "maven.scope": {"context":["workspace","word","group","dependency"],"value":{"type":"ref","name":"mavenScope","value":{"type":"enum","values":["compile","provided","runtime","test","system"]}}},
  "socket.dev": {"context":["workspace","word","group","dependency"],"value":{"type":"true"}},
  "socket.unknown": {"context":["word"],"value":{"type":"true"}},
} as const satisfies FactsSBOMDeclarations

/** A `match`'s patterns over FactsSBOM's predicates and these. */
export class Scope extends FactsSBOMScope {
  readonly example = {
    /** `example.license(word, value)`, stated. */
    license: <E1 = FactDeclared<typeof DECLARATIONS, 'example.license', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.license', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.license', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.license', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.license', 0>>(value)] as const),
    /** `example.stage(workspace, word, group, dependency, value)`, stated. */
    stage: <E4 = FactDeclared<typeof DECLARATIONS, 'example.stage', 0>>(workspace?: FactSlot<'workspace'>, word?: FactWordSlot, group?: FactSlot<'group'>, dependency?: FactSlot<'dependency'>, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.stage', 0>, E4>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'group'>, FactVar<'dependency'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.stage', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.stage', [this.term('workspace', workspace), this.word(word), this.term('group', group), this.term('dependency', dependency), this.value<FactDeclared<typeof DECLARATIONS, 'example.stage', 0>>(value)] as const),
    /** `example.repository(word, value)`, stated. */
    repository: <E1 = FactDeclared<typeof DECLARATIONS, 'example.repository', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.repository', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.repository', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.repository', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.repository', 0>>(value)] as const),
    /** `example.digest(word, value)`, stated. */
    digest: <E1 = FactDeclared<typeof DECLARATIONS, 'example.digest', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.digest', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.digest', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.digest', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.digest', 0>>(value)] as const),
    /** `example.advisory(word, value)`, stated. */
    advisory: <E1 = FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.advisory', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'example.advisory', 0>>(value)] as const),
  }

  readonly maven = {
    /** `maven.scope(workspace, word, group, dependency, value)`, stated. */
    scope: <E4 = FactDeclared<typeof DECLARATIONS, 'maven.scope', 0>>(workspace?: FactSlot<'workspace'>, word?: FactWordSlot, group?: FactSlot<'group'>, dependency?: FactSlot<'dependency'>, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'maven.scope', 0>, E4>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'group'>, FactVar<'dependency'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'maven.scope', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('maven.scope', [this.term('workspace', workspace), this.word(word), this.term('group', group), this.term('dependency', dependency), this.value<FactDeclared<typeof DECLARATIONS, 'maven.scope', 0>>(value)] as const),
  }

  readonly socket = {
    /** `socket.dev(workspace, word, group, dependency, value)`, stated. */
    dev: <E4 = FactDeclared<typeof DECLARATIONS, 'socket.dev', 0>>(workspace?: FactSlot<'workspace'>, word?: FactWordSlot, group?: FactSlot<'group'>, dependency?: FactSlot<'dependency'>, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'socket.dev', 0>, E4>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'group'>, FactVar<'dependency'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'socket.dev', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('socket.dev', [this.term('workspace', workspace), this.word(word), this.term('group', group), this.term('dependency', dependency), this.value<FactDeclared<typeof DECLARATIONS, 'socket.dev', 0>>(value)] as const),
    /** `socket.unknown(word, value)`, stated. */
    unknown: <E1 = FactDeclared<typeof DECLARATIONS, 'socket.unknown', 0>>(word?: FactWordSlot, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'socket.unknown', 0>, E1>): readonly [FactVar<'word'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'socket.unknown', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('socket.unknown', [this.word(word), this.value<FactDeclared<typeof DECLARATIONS, 'socket.unknown', 0>>(value)] as const),
  }
}

/** Statements of FactsSBOM's predicates and these. */
export class Statements extends FactsSBOMStatements {
  readonly example = {
    license: (subject: FactsSBOMSubjectFor<(typeof DECLARATIONS)['example.license']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.license', 0>): void => this.stated('example.license', subject, [value]),
    stage: (subject: FactsSBOMSubjectFor<(typeof DECLARATIONS)['example.stage']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.stage', 0>): void => this.stated('example.stage', subject, [value]),
    repository: (subject: FactsSBOMSubjectFor<(typeof DECLARATIONS)['example.repository']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.repository', 0>): void => this.stated('example.repository', subject, [value]),
    digest: (subject: FactsSBOMSubjectFor<(typeof DECLARATIONS)['example.digest']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.digest', 0>): void => this.stated('example.digest', subject, [value]),
    advisory: (subject: FactsSBOMSubjectFor<(typeof DECLARATIONS)['example.advisory']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'example.advisory', 0>): void => this.stated('example.advisory', subject, [value]),
  }

  readonly maven = {
    scope: (subject: FactsSBOMSubjectFor<(typeof DECLARATIONS)['maven.scope']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'maven.scope', 0>): void => this.stated('maven.scope', subject, [value]),
  }

  readonly socket = {
    dev: (subject: FactsSBOMSubjectFor<(typeof DECLARATIONS)['socket.dev']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'socket.dev', 0>): void => this.stated('socket.dev', subject, [value]),
    unknown: (subject: FactsSBOMSubjectFor<(typeof DECLARATIONS)['socket.unknown']['context']>, value: FactDeclaredValue<typeof DECLARATIONS, 'socket.unknown', 0>): void => this.stated('socket.unknown', subject, [value]),
  }
}

export function queries(): FactsSBOMQueries<Scope> {
  return factsSBOMQueriesOf((recording) => new Scope(recording))
}

export function builder(): FactsSBOMBuilder<Statements> {
  return new FactsSBOMBuilder(FACTS_SBOM_DECLARATIONS, DECLARATIONS, (state) => new Statements(state))
}
