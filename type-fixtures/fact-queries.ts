import { MicroSBOMBuilder } from '@socketsecurity/micrograph/fact-builder'
import { factEngine } from '@socketsecurity/micrograph/fact-engine'
import { cmp, eq, field, glob } from '@socketsecurity/micrograph/fact-query'
import { microSBOMBuilder, microSBOMQueries } from '@socketsecurity/micrograph/micro-sbom-facts'

import { DECLARATIONS, builder, queries } from '../test/helpers/example-facts.generated.js'

import type { MicroSBOMDocument } from '@socketsecurity/micrograph/fact-document'
import type { FactEngine, FactItem, FactResult, FactRunArgs, FactRunnable, FactUnparamed } from '@socketsecurity/micrograph/fact-engine'
import type { FactRow, FactTerm } from '@socketsecurity/micrograph/fact-query'

const q = microSBOMQueries()
const client = queries()

q.match(($) => {
  const [w, k, grp] = $.group()
  $.nope() // error TS2339
  $.name(grp, 'main', 'test') // error TS2554
  $.name(w) // error TS2345
  $.direct('main') // error TS2345
  $.package().graph // error TS2339
  $.closure.member // error TS2339
  $.walk.nope // error TS2339
  $.example // error TS2339
  const [d] = $.package()
  $.direct(undefined, d)
  $.direct(undefined, grp) // error TS2345
  const [node] = $.unresolved()
  $.direct(node, node) // error TS2345
  $.unresolved(grp)
  return [w, k]
})

client.match(($) => {
  const [w, k, grp, d] = $.example.scope()
  $.example.nope() // error TS2339
  $.example.registry(k, undefined, undefined) // error TS2554
  $.example.registry(w) // error TS2345
  $.example.uses(grp) // error TS2345
  const scope = $.example.scope(w, k, grp, d)[4]
  $.example.tier(k, scope) // error TS2345
  $.example.registry(k, scope)
  $.example.count(k, scope) // error TS2345
  const [, advisory] = $.example.advisory()
  $.example.registry(k, advisory) // error TS2345
  const [node] = $.unresolved()
  $.example.node(w, node)
  $.example.node(w, grp)
  $.example.unions.wordOrGroup('main')
  $.example.unions.dependencyOrGroup('main') // error TS2345
  $.example.unions.dependencyOrGroup(node)
  $.example.unions.dependencyOrWorkspace(node) // error TS2345
  const [either] = $.example.unions.wordOrDependencyOrGroup(node)
  $.example.unions.dependencyOrGroup(either)
  return [w, k]
})

q.match(($, test) => {
  const [, k, at] = $.definedAt()
  const [d] = $.package()
  test(at, glob('*')) // error TS2345
  test(at, field('nope', glob('*'))) // error TS2345
  test(at, field('start', glob('*'))) // error TS2345
  test(at, field('start', eq('812'))) // error TS2345
  test(k, cmp('<', 3)) // error TS2345
  test(d, eq(1)) // error TS2345
  return [k]
})

q.match(() => []) // error TS2322

const members = q.match(($) => {
  const [w, k] = $.member()
  return [w, k]
})
const groups = q.match(($) => {
  const [w, , grp] = $.group()
  return [w, grp]
})
const packages = q.match(($) => {
  const [, pkg] = $.package()
  return [pkg]
})
const dependencies = q.match(($) => {
  const [d] = $.package()
  return [d]
})

q.match(($) => {
  const [w, k] = $.rows(members)
  const [, , extra] = $.rows(members) // error TS2493
  $.rows(q.sources(q.paths('group', groups, dependencies))) // error TS2345
  return [w, k]
})

q.except(members, groups) // error TS2345
q.paths('group', members, dependencies) // error TS2345
q.paths('group', groups, packages) // error TS2345
q.why({ packages: dependencies, k: 1, total: false, bySource: false }) // error TS2322
q.terms('word') // error TS2345
q.countBy(q.terms('workspace'), ($, [w]) => $.unreached(w)[1]) // error TS2322
q.countBy(q.terms('workspace'), ($, [w]) => $.member(w)[1], { by: ['java'] }) // error TS2322
q.countBy(q.terms('workspace'), ($, [w]) => $.environment(w)[1], { by: ['java', 'deeper'] }) // error TS2322
q.explain({ packages, attach: { at: ($, [w, k]) => $.definedAt(w, k)[2] } }) // error TS2345

const ids = q.query({ ids: 'list' }, (param) =>
  q.match(($) => {
    const [, pkg] = $.package(undefined, param('nope')) // error TS2345
    return [pkg]
  }),
)

const row: FactRow<readonly ['workspace', 'word']> = [0, 0] // error TS2322

export async function runs(document: MicroSBOMDocument): Promise<void> {
  const engine = await factEngine(document)
  await engine.run(ids) // error TS2345
  await engine.run(ids, { params: { other: ['x'] } }) // error TS2769
  await engine.run(q.paths('group', q.terms('group'), dependencies)) // error TS2345
  await engine.run(members, { params: { ids: ['x'] } }) // error TS2769
  return row.length === 3 ? undefined : undefined
}

export function states(): void {
  const spec = microSBOMBuilder()
  const b = builder()
  const producer = b.producer({ tool: 'example' })
  const workspace = producer.workspace()
  const app = workspace.member('app')
  const alpha = workspace.dependency('alpha@1.0.0')
  spec.state.example // error TS2339
  b.state.example.registry(producer.package('alpha@1.0.0'), 'https://registry.example')
  b.state.example.registry(app, 'x') // error TS2345
  b.state.example.registry(producer.package('alpha@1.0.0')) // error TS2554
  b.state.example.scope(app.group('main'), 'build') // error TS2345
  b.state.example.nope(app) // error TS2339
  b.state.example.pair(producer.terms('a', 'b'), 'x', 1)
  b.state.example.pair(producer.terms('a', 'b'), 'x', 'y') // error TS2345
  b.state.example.node(producer.terms(workspace, app.dependency(alpha)))
  b.state.definedAt(app, { file: 'pom.xml' })
  b.state.definedAt(producer.terms(workspace, 'app'), { file: 'pom.xml' }) // error TS2345
  b.state('definedAt', app, { file: 'pom.xml' }) // error TS2349
  new MicroSBOMBuilder(DECLARATIONS, DECLARATIONS, (state) => state) // error TS2740
}

export async function stated(engine: FactEngine): Promise<readonly (readonly [FactTerm<'graph'>, FactTerm<'workspace'>, FactTerm<'word'>])[]> {
  const result = await engine.run(q.match(($) => $.member()))
  return result.status === 'ok' ? result.items : []
}

export async function every<Q extends FactUnparamed>(engine: FactEngine, query: Q): Promise<readonly FactItem<Q>[]> {
  const result = await engine.run(query)
  return result.status === 'ok' ? result.items : []
}

export async function passed<Q extends FactRunnable>(engine: FactEngine, query: Q, ...options: FactRunArgs<Q>): Promise<FactResult<FactItem<Q>>> {
  return engine.run(query, ...options)
}

export async function unpassed<Q extends FactRunnable>(engine: FactEngine, query: Q): Promise<FactResult<FactItem<Q>>> {
  return engine.run(query) // error TS2769
}
