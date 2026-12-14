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
  FactBoundSort,
  FactClosureOptions,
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
  "example.scope": {"context":["workspace","word","group","dependency"],"value":{"type":"enum","values":["runtime","test"]}},
  "example.registry": {"context":["word"],"value":{"type":"string"}},
  "example.hidden": {"context":["word"],"value":{"type":"string"},"written":false},
  "example.pair": {"context":["word","word"],"values":[{"type":"string"},{"type":"natural"}]},
  "example.node": {"context":["workspace",["dependency","group"]]},
  "example.uses": {"context":["dependency","dependency"]},
  "example.unions.wordOrDependency": {"context":[["word","dependency"]]},
  "example.unions.wordOrGroup": {"context":[["word","group"]]},
  "example.unions.dependencyOrGroup": {"context":[["dependency","group"]]},
  "example.unions.wordOrDependencyOrGroup": {"context":[["word","dependency","group"]]},
  "example.unions.wordOrWorkspace": {"context":[["word","workspace"]]},
  "example.unions.dependencyOrWorkspace": {"context":[["dependency","workspace"]]},
  "example.unions.wordOrDependencyOrWorkspace": {"context":[["word","dependency","workspace"]]},
  "example.unions.groupOrWorkspace": {"context":[["group","workspace"]]},
  "example.unions.wordOrGroupOrWorkspace": {"context":[["word","group","workspace"]]},
  "example.unions.dependencyOrGroupOrWorkspace": {"context":[["dependency","group","workspace"]]},
  "example.unions.wordOrDependencyOrGroupOrWorkspace": {"context":[["word","dependency","group","workspace"]]},
  "example.link": {"context":[["dependency","group"],["dependency","group"]]},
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
          this.closed('example.uses', [this.term('dependency', from), this.term('dependency', to)] as const, options),
        link: <A0 extends FactSlot<FactUnion<'dependency' | 'group'>> = undefined, A1 extends FactSlot<FactUnion<'dependency' | 'group'>> = undefined>(from?: A0, to?: A1, options: FactClosureOptions = {}): readonly [FactVar<FactBoundSort<FactUnion<'dependency' | 'group'>, A0>>, FactVar<FactBoundSort<FactUnion<'dependency' | 'group'>, A1>>] =>
          this.closed('example.link', [this.union<'dependency' | 'group', A0>(['dependency', 'group'], from), this.union<'dependency' | 'group', A1>(['dependency', 'group'], to)] as const, options),
      },
    }
  }

  readonly example = {
    /** `example.scope(workspace, word, group, dependency, value)`, stated. */
    scope: <E4 = FactDeclared<typeof DECLARATIONS, 'example.scope', 0>>(workspace?: FactSlot<'workspace'>, word?: FactWordSlot, group?: FactSlot<'group'>, dependency?: FactSlot<'dependency'>, value?: FactValueSlot<FactDeclared<typeof DECLARATIONS, 'example.scope', 0>, E4>): readonly [FactVar<'workspace'>, FactVar<'word'>, FactVar<'group'>, FactVar<'dependency'>, FactVar<FactValue<FactDeclared<typeof DECLARATIONS, 'example.scope', 0>>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.scope', [this.term('workspace', workspace), this.word(word), this.term('group', group), this.term('dependency', dependency), this.value<FactDeclared<typeof DECLARATIONS, 'example.scope', 0>>(value)] as const),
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
    node: <A1 extends FactSlot<FactUnion<'dependency' | 'group'>> = undefined>(workspace?: FactSlot<'workspace'>, dependencyOrGroup?: A1): readonly [FactVar<'workspace'>, FactVar<FactBoundSort<FactUnion<'dependency' | 'group'>, A1>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.node', [this.term('workspace', workspace), this.union<'dependency' | 'group', A1>(['dependency', 'group'], dependencyOrGroup)] as const),
    /** `example.uses(dependency, dependency2)`, stated. */
    uses: (dependency?: FactSlot<'dependency'>, dependency2?: FactSlot<'dependency'>): readonly [FactVar<'dependency'>, FactVar<'dependency'>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.uses', [this.term('dependency', dependency), this.term('dependency', dependency2)] as const),
    unions: {
      /** `example.unions.wordOrDependency(wordOrDependency)`, stated. */
      wordOrDependency: <A0 extends FactSlot<FactUnion<'word' | 'dependency'>> = undefined>(wordOrDependency?: A0): readonly [FactVar<FactBoundSort<FactUnion<'word' | 'dependency'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.wordOrDependency', [this.union<'word' | 'dependency', A0>(['word', 'dependency'], wordOrDependency)] as const),
      /** `example.unions.wordOrGroup(wordOrGroup)`, stated. */
      wordOrGroup: <A0 extends FactSlot<FactUnion<'word' | 'group'>> = undefined>(wordOrGroup?: A0): readonly [FactVar<FactBoundSort<FactUnion<'word' | 'group'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.wordOrGroup', [this.union<'word' | 'group', A0>(['word', 'group'], wordOrGroup)] as const),
      /** `example.unions.dependencyOrGroup(dependencyOrGroup)`, stated. */
      dependencyOrGroup: <A0 extends FactSlot<FactUnion<'dependency' | 'group'>> = undefined>(dependencyOrGroup?: A0): readonly [FactVar<FactBoundSort<FactUnion<'dependency' | 'group'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.dependencyOrGroup', [this.union<'dependency' | 'group', A0>(['dependency', 'group'], dependencyOrGroup)] as const),
      /** `example.unions.wordOrDependencyOrGroup(wordOrDependencyOrGroup)`, stated. */
      wordOrDependencyOrGroup: <A0 extends FactSlot<FactUnion<'word' | 'dependency' | 'group'>> = undefined>(wordOrDependencyOrGroup?: A0): readonly [FactVar<FactBoundSort<FactUnion<'word' | 'dependency' | 'group'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.wordOrDependencyOrGroup', [this.union<'word' | 'dependency' | 'group', A0>(['word', 'dependency', 'group'], wordOrDependencyOrGroup)] as const),
      /** `example.unions.wordOrWorkspace(wordOrWorkspace)`, stated. */
      wordOrWorkspace: <A0 extends FactSlot<FactUnion<'word' | 'workspace'>> = undefined>(wordOrWorkspace?: A0): readonly [FactVar<FactBoundSort<FactUnion<'word' | 'workspace'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.wordOrWorkspace', [this.union<'word' | 'workspace', A0>(['word', 'workspace'], wordOrWorkspace)] as const),
      /** `example.unions.dependencyOrWorkspace(dependencyOrWorkspace)`, stated. */
      dependencyOrWorkspace: <A0 extends FactSlot<FactUnion<'dependency' | 'workspace'>> = undefined>(dependencyOrWorkspace?: A0): readonly [FactVar<FactBoundSort<FactUnion<'dependency' | 'workspace'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.dependencyOrWorkspace', [this.union<'dependency' | 'workspace', A0>(['dependency', 'workspace'], dependencyOrWorkspace)] as const),
      /** `example.unions.wordOrDependencyOrWorkspace(wordOrDependencyOrWorkspace)`, stated. */
      wordOrDependencyOrWorkspace: <A0 extends FactSlot<FactUnion<'word' | 'dependency' | 'workspace'>> = undefined>(wordOrDependencyOrWorkspace?: A0): readonly [FactVar<FactBoundSort<FactUnion<'word' | 'dependency' | 'workspace'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.wordOrDependencyOrWorkspace', [this.union<'word' | 'dependency' | 'workspace', A0>(['word', 'dependency', 'workspace'], wordOrDependencyOrWorkspace)] as const),
      /** `example.unions.groupOrWorkspace(groupOrWorkspace)`, stated. */
      groupOrWorkspace: <A0 extends FactSlot<FactUnion<'group' | 'workspace'>> = undefined>(groupOrWorkspace?: A0): readonly [FactVar<FactBoundSort<FactUnion<'group' | 'workspace'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.groupOrWorkspace', [this.union<'group' | 'workspace', A0>(['group', 'workspace'], groupOrWorkspace)] as const),
      /** `example.unions.wordOrGroupOrWorkspace(wordOrGroupOrWorkspace)`, stated. */
      wordOrGroupOrWorkspace: <A0 extends FactSlot<FactUnion<'word' | 'group' | 'workspace'>> = undefined>(wordOrGroupOrWorkspace?: A0): readonly [FactVar<FactBoundSort<FactUnion<'word' | 'group' | 'workspace'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.wordOrGroupOrWorkspace', [this.union<'word' | 'group' | 'workspace', A0>(['word', 'group', 'workspace'], wordOrGroupOrWorkspace)] as const),
      /** `example.unions.dependencyOrGroupOrWorkspace(dependencyOrGroupOrWorkspace)`, stated. */
      dependencyOrGroupOrWorkspace: <A0 extends FactSlot<FactUnion<'dependency' | 'group' | 'workspace'>> = undefined>(dependencyOrGroupOrWorkspace?: A0): readonly [FactVar<FactBoundSort<FactUnion<'dependency' | 'group' | 'workspace'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.dependencyOrGroupOrWorkspace', [this.union<'dependency' | 'group' | 'workspace', A0>(['dependency', 'group', 'workspace'], dependencyOrGroupOrWorkspace)] as const),
      /** `example.unions.wordOrDependencyOrGroupOrWorkspace(wordOrDependencyOrGroupOrWorkspace)`, stated. */
      wordOrDependencyOrGroupOrWorkspace: <A0 extends FactSlot<FactUnion<'word' | 'dependency' | 'group' | 'workspace'>> = undefined>(wordOrDependencyOrGroupOrWorkspace?: A0): readonly [FactVar<FactBoundSort<FactUnion<'word' | 'dependency' | 'group' | 'workspace'>, A0>>] & { readonly graph: FactVar<'graph'> } =>
        this.stated('example.unions.wordOrDependencyOrGroupOrWorkspace', [this.union<'word' | 'dependency' | 'group' | 'workspace', A0>(['word', 'dependency', 'group', 'workspace'], wordOrDependencyOrGroupOrWorkspace)] as const),
    },
    /** `example.link(dependencyOrGroup, dependencyOrGroup2)`, stated. */
    link: <A0 extends FactSlot<FactUnion<'dependency' | 'group'>> = undefined, A1 extends FactSlot<FactUnion<'dependency' | 'group'>> = undefined>(dependencyOrGroup?: A0, dependencyOrGroup2?: A1): readonly [FactVar<FactBoundSort<FactUnion<'dependency' | 'group'>, A0>>, FactVar<FactBoundSort<FactUnion<'dependency' | 'group'>, A1>>] & { readonly graph: FactVar<'graph'> } =>
      this.stated('example.link', [this.union<'dependency' | 'group', A0>(['dependency', 'group'], dependencyOrGroup), this.union<'dependency' | 'group', A1>(['dependency', 'group'], dependencyOrGroup2)] as const),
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
    unions: {
      wordOrDependency: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.wordOrDependency']['context']>): void => this.stated('example.unions.wordOrDependency', subject, []),
      wordOrGroup: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.wordOrGroup']['context']>): void => this.stated('example.unions.wordOrGroup', subject, []),
      dependencyOrGroup: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.dependencyOrGroup']['context']>): void => this.stated('example.unions.dependencyOrGroup', subject, []),
      wordOrDependencyOrGroup: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.wordOrDependencyOrGroup']['context']>): void => this.stated('example.unions.wordOrDependencyOrGroup', subject, []),
      wordOrWorkspace: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.wordOrWorkspace']['context']>): void => this.stated('example.unions.wordOrWorkspace', subject, []),
      dependencyOrWorkspace: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.dependencyOrWorkspace']['context']>): void => this.stated('example.unions.dependencyOrWorkspace', subject, []),
      wordOrDependencyOrWorkspace: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.wordOrDependencyOrWorkspace']['context']>): void => this.stated('example.unions.wordOrDependencyOrWorkspace', subject, []),
      groupOrWorkspace: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.groupOrWorkspace']['context']>): void => this.stated('example.unions.groupOrWorkspace', subject, []),
      wordOrGroupOrWorkspace: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.wordOrGroupOrWorkspace']['context']>): void => this.stated('example.unions.wordOrGroupOrWorkspace', subject, []),
      dependencyOrGroupOrWorkspace: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.dependencyOrGroupOrWorkspace']['context']>): void => this.stated('example.unions.dependencyOrGroupOrWorkspace', subject, []),
      wordOrDependencyOrGroupOrWorkspace: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.unions.wordOrDependencyOrGroupOrWorkspace']['context']>): void => this.stated('example.unions.wordOrDependencyOrGroupOrWorkspace', subject, []),
    },
    link: (subject: MicroSBOMSubjectFor<(typeof DECLARATIONS)['example.link']['context']>): void => this.stated('example.link', subject, []),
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
