import { describe, expect, it } from 'vitest'

import { MICRO_SBOM_HEADER } from '../format/document.js'
import { Q } from './graph-query.js'
import {
  MICRO_SBOM_OVERLAYS,
  defineGraphOverlayRegistry,
} from '../overlay/overlay-registry.js'
import { MicroSBOMOverlays } from '../overlay/overlay.js'
import { microSBOMQueryEngine } from './micro-sbom-query.js'
import { SOCKET_OVERLAYS, SOCKET_UNRESOLVED_OVERLAYS } from '../socket/socket-overlays.js'
import { NATIVE, documentText, subjectPaths } from '../testing/test-query.js'
import { answered, identity } from '../testing/test-utils.js'

import type { GraphQueryEngine } from './graph-query.js'
import type { MicroSBOMOverlayValues } from '../overlay/overlay-registry.js'
import type { SocketOverlayValues } from '../socket/socket-overlays.js'

const REGISTRY = defineGraphOverlayRegistry<
  MicroSBOMOverlayValues & SocketOverlayValues
>({ ...MICRO_SBOM_OVERLAYS, ...SOCKET_OVERLAYS })

// D's test group lists x; its main group reaches x through y. C lists y and
// x; B lists D as a module.
const DOC: unknown[] = [
  MICRO_SBOM_HEADER,
  { type: 'package', id: 'x@1' },
  { type: 'package', id: 'y@1' },
  { type: 'dependency', package: 1 },
  { type: 'dependency', package: 2, dependsOn: [3] },
  { type: 'dependency', member: 12 },
  { type: 'dependencyGroup', name: 'main', direct: [4] },
  { type: 'dependencyGroup', name: 'test', direct: [3] },
  { type: 'dependencyGroup', name: 'main', direct: [5] },
  { type: 'dependencyGroup', name: 'main', direct: [4, 3] },
  { type: 'member', key: 'B', dependencyGroups: [8] },
  { type: 'member', key: 'C', dependencyGroups: [9] },
  { type: 'member', key: 'D', dependencyGroups: [6, 7] },
  { type: 'workspace', root: 10, members: [10, 11, 12] },
  { type: 'producer', tool: 't', workspaces: [13] },
]

async function engine(
  unresolvedOverlays: readonly string[] = SOCKET_UNRESOLVED_OVERLAYS,
): Promise<GraphQueryEngine> {
  const overlays = await MicroSBOMOverlays.load(DOC, identity, REGISTRY)
  const numbering = await overlays.store.numbering()
  const node = (position: number) => numbering.nodeAt(position) ?? -1
  overlays.set('socket.unknown', [node(1)], true)
  overlays.set('maven.scope', [14, 13, 12, 7, 3].map(node), 'test')
  return microSBOMQueryEngine(NATIVE, documentText(DOC), overlays, { unresolvedOverlays })
}

const USES = Q.subjects('group').under('use')

describe('MicroSBOM queries through the generic engine', () => {
  it('filters uses by a host overlay and names their packages', async () => {
    const found = await engine()
    const test = USES.where(Q.overlay('maven.scope').eq('test'))
    const uses = answered(await found.run(found.compile(test)))
    expect(await subjectPaths(uses.value)).toEqual([[14, 13, 12, 7, 3]])
    const packages = answered(
      await found.run(found.compile(test.ends().follow('subject'))),
    )
    expect(packages.value).toMatchObject({ nodes: [1] })
  })

  it('explains packages an overlay picks', async () => {
    const found = await engine()
    const tested = Q.nodes('package').intersect(USES.where(Q.overlay('maven.scope').eq('test')).ends().follow('subject'))
    const why = answered(await found.run(found.compile(Q.why(tested, 2, { total: true }))))
    expect(why.value).toEqual({
      sort: 'why',
      listings: [{ package: 1, paths: [[{ source: 7, nodes: [3] }], [{ source: 9, nodes: [3] }]], total: 4 }],
    })
  })

  it('reads the unknown overlay as unresolved packages', async () => {
    const found = await engine()
    const result = await found.run(
      found.compile(
        USES.where(Q.overlay('socket.unknown').exists().on('package')).up(
          'member',
        ),
      ),
    )
    expect(result.problems).toEqual([{ kind: 'unresolved', nodes: [3] }])
    const members = answered(result)
    expect(await subjectPaths(members.value)).toEqual([
      [14, 13, 11],
      [14, 13, 12],
    ])
    expect(members.caveat).toEqual([3])
  })

  it('reads no overlay as unresolved unless the host names it', async () => {
    const found = await engine([])
    const result = await found.run(found.compile(USES.up('member')))
    expect(result.problems).toEqual([])
  })
})

// The main group reaches 5, which is unresolved; the workspace's unreached
// lists 6, which the host marks as the end of a member dependency it names.
const UNREACHED: unknown[] = [
  MICRO_SBOM_HEADER,
  { type: 'package', id: 'x@1' },
  { type: 'package', id: 'y@1' },
  { type: 'package', id: 'z@1' },
  { type: 'dependency', package: 1 },
  { type: 'dependency', package: 2, unresolved: true },
  { type: 'dependency', package: 3 },
  { type: 'dependencyGroup', name: 'main', direct: [4, 5] },
  { type: 'member', key: '.', dependencyGroups: [7] },
  { type: 'workspace', root: 8, members: [8], unreached: [6] },
  { type: 'producer', tool: 't', workspaces: [9] },
]

describe('the caveat of a lowering', () => {
  async function unresolvedOf(query: Parameters<GraphQueryEngine['compile']>[0]): Promise<unknown> {
    const overlays = await MicroSBOMOverlays.load(UNREACHED, identity, REGISTRY)
    const numbering = await overlays.store.numbering()
    const node = (position: number) => numbering.nodeAt(position) ?? -1
    overlays.state('writtenAt', [10, 9, 8, 6].map(node), { file: 'a.lock' })
    const found = microSBOMQueryEngine(NATIVE, documentText(UNREACHED), overlays, {
      unresolvedOverlays: ['writtenAt'],
    })
    return (await found.run(found.compile(query))).problems
  }

  it.each([
    ['every member', Q.subjects('member')],
    ['one member', Q.subjects('member', 'key', '.')],
    ['every workspace', Q.subjects('workspace')],
  ])('names what each walk of a member dependency passes, below %s', async (_, above) => {
    expect(await unresolvedOf(above.under('memberDependency'))).toEqual([{ kind: 'unresolved', nodes: [5, 6] }])
  })

  it('names only what the group walk passes for uses', async () => {
    expect(await unresolvedOf(Q.subjects('group').under('use'))).toEqual([{ kind: 'unresolved', nodes: [5] }])
  })
})
