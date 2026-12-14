import { describe, expect, it } from 'vitest'

import { MicroSBOMBuilder } from '@socketsecurity/micrograph/fact-builder'
import { FactQueryError, factEngine } from '@socketsecurity/micrograph/fact-engine'
import { FactParamQuery, cmp, eq, field, glob } from '@socketsecurity/micrograph/fact-query'
import { MICRO_SBOM_DECLARATIONS, microSBOMBuilder, microSBOMQueries } from '@socketsecurity/micrograph/micro-sbom-facts'

import { DECLARATIONS, Scope, Statements, builder, queries } from '../helpers/example-facts.generated.js'
import { FAILUREACCESS, example } from '../helpers/test-domain.js'

import type { MicroSBOMSubject } from '@socketsecurity/micrograph/fact-builder'
import type { MicroSBOMDocument } from '@socketsecurity/micrograph/fact-document'
import type { FactResult } from '@socketsecurity/micrograph/fact-engine'
import type {
  FactBinding,
  FactExpr,
  FactQueryJson,
  FactSlot,
  FactTerm,
  FactUnion,
  FactUnionMember,
  FactUnionTerm,
  FactVar,
} from '@socketsecurity/micrograph/fact-query'

type Runnable = FactExpr<'rows' | 'answer', unknown, FactBinding>

const FA1 = 'pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar'
const FA2 = FAILUREACCESS
const GUAVA = 'pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar'
const JIMFS = 'pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar'

/** RS §10's Maven reactor, as docs/query-language.md §10 lists it. */
async function reactor(): Promise<MicroSBOMDocument> {
  const b = microSBOMBuilder()
  const workspace = b.producer({ tool: 'maven', source: 'pom.xml' }).workspace()
  const parent = workspace.member('org.example:parent').root()
  const a = workspace.member('org.example:a').memberPackage('pkg:maven/org.example/a@1.0')
  const bee = workspace.member('org.example:b')
  const fa1 = workspace.dependency(FA1)
  const fa2 = workspace.dependency(FA2)
  const guava = workspace.dependency(GUAVA).dependsOn(fa2)
  const managed = workspace.dependency(GUAVA).dependsOn(fa1)
  a.group('main').direct(guava)
  a.group('test').direct(guava)
  bee.group('main').direct(workspace.dependency(JIMFS).dependsOn(managed), workspace.module(a).dependsOn(managed))
  b.state.environment(workspace, { java: '21.0.3', maven: '3.9.9' })
  b.state.definedAt(parent, { file: 'pom.xml' })
  b.state.definedAt(a, { file: 'a/pom.xml' })
  b.state.definedAt(bee, { file: 'b/pom.xml' })
  b.state.declaredAt(a.dependency(guava), { file: 'a/pom.xml', start: 812, end: 961 })
  await workspace.commit()
  return b.finish()
}

type Case = { readonly query: FactQueryJson; readonly params?: { readonly [name: string]: readonly string[] }; readonly answer: unknown }

function documented(): readonly Case[] {
  return JSON.parse(example('query-language.md'))
}

function items<I>(result: FactResult<I>): readonly I[] | FactResult<I> {
  return result.status === 'ok' ? result.items : result
}

// Variables by first appearance in each match, so a query reads the same whatever it names them.
function renamed(json: unknown, names = new Map<string, string>()): unknown {
  if (typeof json === 'string') {
    if (!json.startsWith('?')) {
      return json
    }
    const known = names.get(json) ?? `?${names.size}`
    names.set(json, known)
    return known
  }
  if (Array.isArray(json)) {
    return json.map((item: unknown) => renamed(item, names))
  }
  if (typeof json === 'object' && json !== null) {
    const scope = 'patterns' in json ? new Map<string, string>() : names
    return Object.fromEntries(Object.entries(json).map(([name, member]) => [name, renamed(member, scope)]))
  }
  return json
}

const q = microSBOMQueries()

const packageNamed = (id: string) =>
  q.match(($) => {
    const [, pkg] = $.package(undefined, id)
    return [pkg]
  })

const dependencyOf = (id: string) =>
  q.match(($) => {
    const [d] = $.package(undefined, id)
    return [d]
  })

const memberGroups = q.match(($) => {
  const [w, k, grp] = $.group()
  return [w, k, grp]
})

const ids = q.query({ ids: 'list' }, (param) =>
  q.match(($) => {
    const [d, x] = $.package(undefined, param('ids'))
    return [x, d]
  }),
)

const EXAMPLES: readonly (FactExpr<'rows' | 'answer', unknown, FactBinding> | typeof ids)[] = [
  q.match(($) => {
    const [w, k, grp] = $.group()
    $.name(grp, 'test')
    const [, d] = $.walk.group(grp)
    return [w, k, grp, d]
  }),
  q.match(($) => {
    const [j] = $.package(undefined, JIMFS)
    const [, d] = $.closure.dependsOn(j)
    const [, x] = $.package(d)
    return [x]
  }),
  ids,
  q.match(($) => {
    const tool = $.tool()
    return [tool.graph, tool[0]]
  }),
  q.except(
    q.match(($) => {
      const [w, k] = $.member()
      return [w, k]
    }),
    q.match(($) => {
      const [w, k] = $.group()
      return [w, k]
    }),
  ),
  q.match(($) => {
    const [d] = $.rows(dependencyOf(GUAVA))
    const [grp] = $.direct(undefined, d)
    return [grp]
  }),
  q.match(($, test) => {
    const [, k, at] = $.definedAt()
    test(at, field('file', glob('*/pom.xml')))
    return [k]
  }),
  q.terms('workspace'),
  q.count(q.paths('group', q.terms('group'), dependencyOf(FA2))),
  q.depth(q.paths('group', memberGroups, dependencyOf(FA2)), { bySource: true }),
  q.sources(q.paths('group', memberGroups, dependencyOf(FA1))),
  q.why({ packages: packageNamed(FA2), k: 3, total: true, bySource: true }),
  q.introducedBy(packageNamed(FA2)),
  q.dependents(packageNamed(FA1)),
  q.dependencies(packageNamed(JIMFS)),
  q.dropped({ packages: packageNamed(GUAVA), bySource: true }),
  q.variants(),
  q.countBy(q.terms('workspace'), ($, [workspace]) => $.environment(workspace)[1], { by: ['java'] }),
  q.explain({
    packages: packageNamed(FA2),
    sources: q.domainSources,
    attach: {
      declaredAt: ($, [w, k, , d]) => $.declaredAt(w, k, d)[3],
      definedAt: ($, [w, k]) => $.definedAt(w, k)[2],
    },
  }),
]

describe('typed fact queries', () => {
  it('write the documented examples', () => {
    const cases = documented()
    expect(EXAMPLES.map((query) => renamed(query.json))).toEqual(cases.map((known) => renamed(known.query)))
  })

  it('answer the documented examples', async () => {
    const engine = await factEngine(await reactor())
    const cases = documented()
    for (const [at, query] of EXAMPLES.entries()) {
      const known = cases[at]
      const answer =
        query instanceof FactParamQuery ? await engine.run(query, { params: { ids: [GUAVA, JIMFS] } }) : await engine.run(query)
      expect(items(answer), JSON.stringify(known?.query)).toEqual(known?.answer)
    }
    engine.close()
  })

  it('stream chunks as they are written, runs at once on one engine', async () => {
    const engine = await factEngine(await reactor())
    const reads = EXAMPLES[0]
    if (reads === undefined || reads instanceof FactParamQuery) {
      throw new Error('No first example')
    }
    const chunks = []
    for await (const chunk of engine.stream(reads, { maxChunkBytes: 1 })) {
      chunks.push(chunk)
    }
    expect(chunks.map((chunk) => (chunk.chunk === 'items' ? chunk.value.items.length : chunk.status))).toEqual([1, 1, 'ok'])
    const answers = await Promise.all(Array.from({ length: 8 }, () => engine.run(q.terms('dependency'))))
    for (const answer of answers) {
      expect(items(answer)).toEqual([[0], [1], [2], [3], [4], [5]])
    }
    engine.close()
  })

  it('answer runs in flight together as each answers alone', async () => {
    const engine = await factEngine(await reactor())
    const runs = EXAMPLES.flatMap((query) => (query instanceof FactParamQuery ? [] : [query]))
    const alone = []
    for (const query of runs) {
      alone.push(items(await engine.run(query)))
    }
    const streams = runs.map((query) => engine.stream(query, { maxChunkBytes: 1 })[Symbol.asyncIterator]())
    const together: unknown[][] = runs.map(() => [])
    const open = new Set(streams.keys())
    while (open.size > 0) {
      const pulled = await Promise.all([...open].map(async (at) => [at, await streams[at]?.next()] as const))
      for (const [at, next] of pulled) {
        if (next === undefined || next.done === true) {
          open.delete(at)
        } else if (next.value.chunk === 'items') {
          together[at]?.push(...next.value.value.items)
        } else {
          expect(next.value.status).toBe('ok')
        }
      }
    }
    expect(together).toEqual(alone)
    engine.close()
  })

  it('type rows by their variables', async () => {
    const engine = await factEngine(await reactor())
    const answer = await engine.run(
      q.match(($) => {
        const [w, k, grp] = $.group()
        return [w, k, grp]
      }),
    )
    const rows: readonly (readonly [FactTerm<'graph'>, FactTerm<'workspace'>, FactTerm<'word'>, FactTerm<'group'>])[] =
      answer.status === 'ok' ? answer.items : []
    expect(rows).toEqual([[0, 0, 2, 1], [0, 0, 2, 2], [0, 0, 3, 0]])
    engine.close()
  })

  it('pass budgets through and fail whole', async () => {
    const engine = await factEngine(await reactor())
    const steps = await engine.run(q.terms('dependency'), { budget: 1 })
    expect(steps.status === 'error' ? steps.error.kind : steps.status).toBe('steps')
    const memory = await engine.run(q.terms('dependency'), { memoryLimit: 1 })
    expect(memory.status === 'error' ? memory.error.kind : memory.status).toBe('memory')
    const missing = await engine.run(ids, { params: { ids: [] } })
    expect(items(missing)).toEqual([])
    const refused = engine.run(q.match(($) => [$.package()[0]]), { limits: { maxDepth: 64, maxNodes: 1, maxParamValues: 1 } })
    await expect(refused).rejects.toBeInstanceOf(FactQueryError)
    await expect(refused).rejects.toMatchObject({ rule: 'limit', message: expect.stringMatching(/^The query/) })
    expect(() => engine.stream(q.terms('dependency'), { maxChunkBytes: -1 })).toThrow(RangeError)
    expect(() => {
      engine.cacheLimit = Number.NaN
    }).toThrow(TypeError)
    engine.close()
    await expect(engine.run(q.terms('dependency'))).rejects.toThrow(/^The engine is closed$/)
  })

  it('pass infinite budgets and limits, and name a non-finite depth or bound', async () => {
    const engine = await factEngine(await reactor())
    const all = await engine.run(q.terms('dependency'), {
      budget: Infinity,
      timeLimitMs: Infinity,
      memoryLimit: Infinity,
      limits: { maxDepth: Infinity, maxNodes: Infinity, maxParamValues: Infinity },
    })
    expect(items(all)).toHaveLength(6)
    const below = q.match(($, test) => {
      const [, k, , value] = $.declaredAt()
      test(value, field('start', cmp('<', Infinity)))
      return [k]
    })
    await expect(engine.run(below)).rejects.toThrow(/finite number, not Infinity/)
    await expect(engine.run(q.dependents(packageNamed(FA1), { depth: Infinity }))).rejects.toThrow(/positive whole depth, not Infinity/)
    const at = q.match(($, test) => {
      const [, k, , value] = $.declaredAt()
      test(value, field('start', eq(Infinity)))
      return [k]
    })
    await expect(engine.run(at)).rejects.toThrow('eq takes JSON values')
    const onDate = eq(new Date(0).toJSON())
    Object.assign(onDate.json, { value: new Date(0) })
    const dated = q.match(($, test) => {
      const [, k, , value] = $.declaredAt()
      test(value, field('file', onDate))
      return [k]
    })
    await expect(engine.run(dated)).rejects.toThrow('eq takes JSON values')
    const nan = { maxDepth: Number.NaN, maxNodes: 4096, maxParamValues: 1 }
    await expect(engine.run(q.terms('dependency'), { limits: nan })).rejects.toThrow('The depth limit is no number')
    engine.close()
  })

  it('read a sub-query anew for each rows pattern, and through nested ones', async () => {
    const engine = await factEngine(await reactor())
    const guavas = dependencyOf(GUAVA)
    const twice = q.match(($) => {
      const [one] = $.rows(guavas)
      const [other] = $.rows(guavas)
      return [one, other]
    })
    const pairs = await engine.run(twice)
    expect(items(pairs)).toHaveLength(4)
    const children = q.match(($) => {
      const [d] = $.rows(guavas)
      const [, child] = $.dependsOn(d)
      return [d, child]
    })
    const named = q.match(($) => {
      const [, child] = $.rows(children)
      const [, pkg] = $.package(child)
      return [pkg]
    })
    const fa = q.union(packageNamed(FA1), packageNamed(FA2))
    const [read, known] = await Promise.all([engine.run(named), engine.run(fa)])
    expect(items(read)).toEqual(items(known))
    engine.close()
  })

  it('refuse a rows pattern whose columns repeat or capture a variable', () => {
    const twice = q.union(
      q.match(($) => {
        const [d] = $.package()
        return [d, d]
      }),
      q.match(($) => {
        const [d, child] = $.dependsOn()
        return [d, child]
      }),
    )
    expect(() => q.match(($) => $.rows(twice))).toThrow('left rows repeat a variable')
    const same = q.match(($) => {
      const [d] = $.package()
      return [d, d]
    })
    expect(q.match(($) => $.rows(same)).json['patterns']).toHaveLength(1)
    expect(() =>
      q.match(($) => {
        const [outer] = $.package()
        const captured = q.match(() => [outer])
        return $.rows(captured)
      }),
    ).toThrow('selects variables of its own')
  })

  it('read the domain sources by the names they select', async () => {
    const engine = await factEngine(await reactor())
    expect(q.domainSources.json['select']).toEqual(q.domainSources.names)
    const [given, known] = await Promise.all([
      engine.run(q.countBy(q.domainSources, ($, [workspace]) => $.environment(workspace)[1], { by: ['java'] })),
      engine.run(
        q.countBy(
          q.match(($) => {
            const [w, k, grp] = $.group()
            return [w, k, grp]
          }),
          ($, [workspace]) => $.environment(workspace)[1],
          { by: ['java'] },
        ),
      ),
    ])
    expect(items(given)).toEqual(items(known))
    engine.close()
  })

  it("query a client's predicates by the declarations it builds with", async () => {
    const b = builder()
    const producer = b.producer({ tool: 'example' })
    const workspace = producer.workspace()
    const app = workspace.member('app')
    const alpha = workspace.dependency('alpha@1.0.0')
    app.group('main').direct(alpha)
    await workspace.commit()
    b.state.example.registry(producer.package('alpha@1.0.0'), 'https://registry.example')
    b.state.example.registry(producer.package('beta@1.0.0'), 'file:///mirror')
    b.state.example.advisory(producer.package('alpha@1.0.0'), { id: 'EX-1', severity: 'high' })
    b.state.example.pair(producer.terms('alpha@1.0.0', 'beta@1.0.0'), 'pinned-by', 3)
    const document = await b.finish()
    const client = queries()
    const remote = client.match(($, test) => {
      const [pkg, registry] = $.example.registry()
      test(registry, glob('https://*'))
      const [d] = $.package(undefined, pkg)
      return [d, registry]
    })
    const severe = client.match(($, test) => {
      const [, advisory] = $.example.advisory()
      test(advisory, field('severity', eq('high')))
      return [advisory]
    })
    const pinned = client.match(($) => {
      const [, , reason, rank] = $.example.pair()
      return [reason, rank]
    })
    const engine = await factEngine(document, { predicates: DECLARATIONS })
    const [registries, advisories, pairs] = await Promise.all([engine.run(remote), engine.run(severe), engine.run(pinned)])
    expect(items(registries)).toEqual([[0, 'https://registry.example']])
    expect(items(advisories)).toEqual([[{ id: 'EX-1', severity: 'high' }]])
    expect(items(pairs)).toEqual([['pinned-by', 3]])
    engine.close()
    const spec = await factEngine(document, { predicates: {} })
    await expect(spec.run(remote)).rejects.toMatchObject({ rule: 'predicate', message: expect.stringMatching(/example\.registry/) })
    spec.close()
  })

  it("close over a client's predicate of two columns of one sort", async () => {
    const b = builder()
    const producer = b.producer({ tool: 'example' })
    const workspace = producer.workspace()
    const app = workspace.member('app')
    const [alpha, beta, gamma] = ['alpha@1.0.0', 'beta@1.0.0', 'gamma@1.0.0'].map((id) => workspace.dependency(id))
    if (alpha === undefined || beta === undefined || gamma === undefined) {
      throw new Error('No dependencies')
    }
    app.group('main').direct(alpha, beta, gamma)
    b.state.example.uses(producer.terms(app.dependency(alpha), app.dependency(beta)))
    b.state.example.uses(producer.terms(app.dependency(beta), app.dependency(gamma)))
    await workspace.commit()
    const client = queries()
    const reached = client.match(($) => {
      const [a] = $.package(undefined, 'alpha@1.0.0')
      const [, d] = $.closure.example.uses(a)
      const [, x] = $.package(d)
      return [x]
    })
    const engine = await factEngine(await b.finish(), { predicates: DECLARATIONS })
    const answer = await engine.run(reached)
    expect(items(answer)).toHaveLength(2)
    const spec = await engine.run(client.match(($) => [$.closure.dependsOn()[1]]))
    expect(spec.status).toBe('ok')
    engine.close()
  })

  it('refuse a marks query that would read a non-JSON value', async () => {
    const marks = q.match(($, test) => {
      const [, , d, value] = $.declaredAt()
      test(value, field('start', eq(Number.NaN)))
      return [d]
    })
    await expect(factEngine(await reactor(), { marks })).rejects.toThrow('eq takes JSON values')
  })

  it('read counts and totals past 2^53 as bigints', async () => {
    const b = microSBOMBuilder()
    const workspace = b.producer({ tool: 'maven' }).workspace()
    let below = workspace.dependency('pkg:x/end@1')
    for (let at = 0; at < 54; at += 1) {
      below = workspace.dependency(`pkg:x/d${at}@1`).dependsOn(workspace.dependency(`pkg:x/a${at}@1`).dependsOn(below), workspace.dependency(`pkg:x/b${at}@1`).dependsOn(below))
    }
    workspace.member('app').group('main').direct(below)
    await workspace.commit()
    const engine = await factEngine(await b.finish())
    const end = q.match(($) => [$.package(undefined, 'pkg:x/end@1')[0]])
    const counted = await engine.run(q.count(q.paths('group', q.terms('group'), end)))
    expect(items(counted)).toEqual([{ source: expect.any(Number), target: expect.any(Number), count: 2n ** 54n }])
    const why = await engine.run(q.why({ packages: packageNamed('pkg:x/end@1'), k: 1, total: true, bySource: false }))
    expect(why.status === 'ok' ? why.items.map((item) => item.total) : why).toEqual([2n ** 54n])
    engine.close()
  })

  it('write a workspace read flat in chains and places', async () => {
    const b = microSBOMBuilder()
    const workspace = b.producer({ tool: 'maven' }).workspace()
    const leaf = workspace.dependency('pkg:x/leaf@1')
    workspace.dependency('pkg:x/lone@1').dependsOn(leaf)
    workspace.member('app').group('main').direct(workspace.dependency('pkg:x/other@1'))
    await workspace.commit()
    const engine = await factEngine(await b.finish())
    const paths = q.paths('unreached', q.terms('workspace'), q.match(($) => [$.package(undefined, 'pkg:x/leaf@1')[0]]))
    const [shortest, all] = await Promise.all([engine.run(q.shortest(paths, 2)), engine.run(q.all(paths))])
    const chains = shortest.status === 'ok' ? shortest.items.flatMap((item) => item.chains) : []
    const nodes: readonly FactTerm<'dependency'>[] = chains.map(([, , node]) => node)
    expect(chains).toEqual([[0, 0, 0], [0, 0, 1, 0]])
    expect(nodes).toEqual([0, 1])
    expect(all.status === 'ok' ? all.items.flatMap((item) => item.places) : all).toEqual([[0, 0, 0], [0, 0, 1, 0]])
    engine.close()
  })

  it('count marked dependencies as unresolved', async () => {
    const engine = await factEngine(await reactor(), { marks: dependencyOf(FA1) })
    const answer = await engine.run(q.dependents(packageNamed(FA1)))
    expect(answer.status === 'ok' ? answer.problems : answer).toEqual([{ kind: 'unresolved', dependencies: [1] }])
    engine.close()
  })

  it("decode a union's terms by their sorts, wherever an answer writes them", async () => {
    const b = new MicroSBOMBuilder(MICRO_SBOM_DECLARATIONS, DECLARATIONS, (state) => ({
      typed: new Statements(state),
      raw: (name: string, subject: MicroSBOMSubject) => state(name, subject, []),
    }))
    const other = b.producer({ tool: 'other' }).workspace()
    other.member('lib').group('main')
    await other.commit()
    const producer = b.producer({ tool: 'example' })
    const [first, workspace] = [producer.workspace(), producer.workspace()]
    first.member('cli')
    await first.commit()
    const app = workspace.member('app')
    const alpha = workspace.dependency('alpha@1.0.0')
    const main = app.group('main').direct(alpha)
    const subjects: { readonly [S in FactUnionMember]: MicroSBOMSubject } = {
      word: producer.terms('alpha@1.0.0'),
      dependency: producer.terms(app.dependency(alpha)),
      group: producer.terms(main),
      workspace: producer.terms(workspace),
    }
    const unions = Object.entries(DECLARATIONS).flatMap(([name, entry]) =>
      name.startsWith('example.unions.') && 'context' in entry ? [{ name, sorts: entry.context.flat() }] : [],
    )
    expect(unions).toHaveLength(11)
    for (const { name, sorts } of unions) {
      for (const sort of sorts) {
        b.state.raw(name, subjects[sort])
      }
    }
    b.state.raw('example.link', producer.terms(app.dependency(alpha), main))
    b.state.raw('example.link', producer.terms(main, app.dependency(alpha)))
    await workspace.commit()
    const client = queries()
    const engine = await factEngine(await b.finish(), { predicates: DECLARATIONS })
    const rows = async (query: Runnable): Promise<readonly unknown[]> => {
      const answer = await engine.run(query)
      return answer.status === 'ok' ? answer.items : [answer]
    }
    const cell = async (query: Runnable): Promise<unknown> => {
      const [row] = await rows(query)
      return Array.isArray(row) && row.length === 1 ? row[0] : row
    }
    const terms: { readonly [S in FactUnionMember]: unknown } = {
      word: await cell(client.match(($) => [$.package(undefined, 'alpha@1.0.0')[1]])),
      dependency: await cell(client.match(($) => [$.package(undefined, 'alpha@1.0.0')[0]])),
      group: await cell(client.match(($) => [$.group(undefined, 'app')[2]])),
      workspace: await cell(client.match(($) => [$.member(undefined, 'app')[0]])),
    }
    expect(terms.workspace).toEqual([1, expect.any(Number)])
    const reads = new Map<string, Runnable>([
      ['example.unions.wordOrDependency', client.match(($) => [$.example.unions.wordOrDependency()[0]])],
      ['example.unions.wordOrGroup', client.match(($) => [$.example.unions.wordOrGroup()[0]])],
      ['example.unions.dependencyOrGroup', client.match(($) => [$.example.unions.dependencyOrGroup()[0]])],
      ['example.unions.wordOrDependencyOrGroup', client.match(($) => [$.example.unions.wordOrDependencyOrGroup()[0]])],
      ['example.unions.wordOrWorkspace', client.match(($) => [$.example.unions.wordOrWorkspace()[0]])],
      ['example.unions.dependencyOrWorkspace', client.match(($) => [$.example.unions.dependencyOrWorkspace()[0]])],
      ['example.unions.wordOrDependencyOrWorkspace', client.match(($) => [$.example.unions.wordOrDependencyOrWorkspace()[0]])],
      ['example.unions.groupOrWorkspace', client.match(($) => [$.example.unions.groupOrWorkspace()[0]])],
      ['example.unions.wordOrGroupOrWorkspace', client.match(($) => [$.example.unions.wordOrGroupOrWorkspace()[0]])],
      ['example.unions.dependencyOrGroupOrWorkspace', client.match(($) => [$.example.unions.dependencyOrGroupOrWorkspace()[0]])],
      [
        'example.unions.wordOrDependencyOrGroupOrWorkspace',
        client.match(($) => [$.example.unions.wordOrDependencyOrGroupOrWorkspace()[0]]),
      ],
    ])
    const byText = (items: readonly unknown[]) => [...items].sort((x, y) => JSON.stringify(x).localeCompare(JSON.stringify(y)))
    for (const { name, sorts } of unions) {
      const read = reads.get(name)
      expect(read, name).toBeDefined()
      if (read !== undefined) {
        expect(byText(await rows(read)), name).toEqual(byText(sorts.map((sort) => [{ sort, term: terms[sort] }])))
      }
    }

    const placed = await engine.run(client.match(($) => [$.example.unions.dependencyOrWorkspace()[0], $.member(undefined, 'app')[1]]))
    const typed: readonly (readonly [FactUnionTerm<'dependency' | 'workspace'>, FactTerm<'word'>])[] = placed.status === 'ok' ? placed.items : []
    expect(typed.map(([union]) => union)).toEqual([
      { sort: 'dependency', term: terms.dependency },
      { sort: 'workspace', term: terms.workspace },
    ])
    const kept = client.match(($) => {
      const [d] = $.package(undefined, 'alpha@1.0.0')
      const [same] = $.example.unions.dependencyOrGroup(d)
      const [union] = $.example.unions.dependencyOrGroup()
      $.example.unions.wordOrDependencyOrGroup(union)
      const [word] = $.example.unions.wordOrDependency('alpha@1.0.0')
      return [same, union, word]
    })
    const both: readonly (readonly [FactTerm<'dependency'>, FactUnionTerm<'dependency' | 'group'>, FactTerm<'word'>])[] = await engine
      .run(kept)
      .then((answer) => (answer.status === 'ok' ? answer.items : []))
    expect(both).toEqual([
      [terms.dependency, { sort: 'dependency', term: terms.dependency }, terms.word],
      [terms.dependency, { sort: 'group', term: terms.group }, terms.word],
    ])

    const linked = await engine.run(
      client.match(($) => {
        const [d] = $.package(undefined, 'alpha@1.0.0')
        return [$.closure.example.link(d)[1]]
      }),
    )
    const reached: readonly (readonly [FactUnionTerm<'dependency' | 'group'>])[] = linked.status === 'ok' ? linked.items : []
    expect(reached).toEqual([[{ sort: 'dependency', term: terms.dependency }], [{ sort: 'group', term: terms.group }]])

    const tagged = client.match(($) => {
      const [union] = $.example.unions.wordOrGroupOrWorkspace()
      const [w, k, grp] = $.group()
      return [union, w, k, grp]
    })
    const counted = await rows(client.countBy(tagged, ($, [, , k]) => $.member(undefined, k)[1], { subjects: true }))
    expect(JSON.stringify(counted)).toContain(`{"sort":"workspace","term":${JSON.stringify(terms.workspace)}}`)
    expect(JSON.stringify(counted)).toContain(`{"sort":"group","term":${JSON.stringify(terms.group)}}`)
    const partitioned = client.match(($) => {
      const [union] = $.example.unions.dependencyOrWorkspace()
      const [, , grp] = $.group(undefined, 'app')
      return [union, grp]
    })
    const target = client.match(($) => [$.package(undefined, 'alpha@1.0.0')[0]])
    const sources = await rows(client.count(client.paths('group', partitioned, target)))
    expect(byText(sources.map((item) => (typeof item === 'object' && item !== null && 'source' in item ? item.source : item)))).toEqual(
      byText([[{ sort: 'dependency', term: terms.dependency }], [{ sort: 'workspace', term: terms.workspace }]]),
    )
    const explained = await rows(
      client.explain({
        packages: client.match(($) => [$.package(undefined, 'alpha@1.0.0')[1]]),
        sources: client.domainSources,
        attach: { tag: ($, [w]) => $.example.unions.groupOrWorkspace(w)[0], any: ($) => $.example.unions.wordOrWorkspace()[0] },
      }),
    )
    expect(explained).toEqual([
      expect.objectContaining({
        attributions: [
          { name: 'tag', state: 0, value: terms.workspace },
          { name: 'any', state: 0, value: { sort: 'word', term: terms.word } },
          { name: 'any', state: 0, value: { sort: 'workspace', term: terms.workspace } },
        ],
      }),
    ])
    engine.close()
  })

  it('refuse a variable in a slot of other sorts', () => {
    class Loose extends Scope {
      widened(slot: FactVar<'workspace'>) {
        return this.union<'dependency' | 'group' | 'workspace', FactSlot<FactUnion<'dependency' | 'group' | 'workspace'>>>(['dependency', 'group'], slot)
      }
    }
    expect(() => new Loose(true).widened(new Loose(true).member()[0])).toThrow('A variable of workspace fills a slot of dependency or group')
  })
})
