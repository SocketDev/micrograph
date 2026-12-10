import { describe, expect, it } from 'vitest'

import { RICH_SBOM_HEADER } from '../format/document.js'
import { Q } from './graph-query.js'
import {
  RICH_SBOM_OVERLAYS,
  defineGraphOverlayRegistry,
} from '../overlay/overlay-registry.js'
import { RichSBOMOverlays } from '../overlay/overlay.js'
import { richSBOMQueryEngine } from './rich-sbom-query.js'
import { SOCKET_OVERLAYS, SOCKET_UNRESOLVED_OVERLAYS } from '../socket/socket-overlays.js'
import { answered, identity } from '../testing/test-utils.js'

import type { GraphQueryEngine, GraphQueryValue } from './graph-query.js'
import type { RichSBOMOverlayValues } from '../overlay/overlay-registry.js'
import type { SocketOverlayValues } from '../socket/socket-overlays.js'

const REGISTRY = defineGraphOverlayRegistry<
  RichSBOMOverlayValues & SocketOverlayValues
>({ ...RICH_SBOM_OVERLAYS, ...SOCKET_OVERLAYS })

// D's test group lists x; its main group reaches x through y. C lists y and
// x; B lists D as a module.
const DOC: unknown[] = [
  RICH_SBOM_HEADER,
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
  const overlays = await RichSBOMOverlays.load(DOC, identity, REGISTRY)
  const numbering = await overlays.store.numbering()
  const node = (position: number) => numbering.nodeAt(position) ?? -1
  overlays.set('socket.unknown', [node(1)], true)
  overlays.set('maven.scope', [14, 13, 12, 7, 3].map(node), 'test')
  return richSBOMQueryEngine(DOC, overlays, { unresolvedOverlays })
}

async function pathsOf(
  found: GraphQueryEngine,
  value: GraphQueryValue,
): Promise<number[][]> {
  if (value.sort !== 'subjects') {
    throw new Error(`Expected subjects, not ${value.sort}`)
  }
  const paths: number[][] = []
  for await (const path of value.set.paths(found.space)) {
    paths.push(path)
  }
  return paths.sort((x, y) => x.join().localeCompare(y.join()))
}

const USES = Q.subjects('group').under('use')

describe('Rich SBOM queries through the generic engine', () => {
  it('filters uses by a host overlay and names their packages', async () => {
    const found = await engine()
    const test = USES.where(Q.overlay('maven.scope').eq('test'))
    const uses = answered(await found.run(found.compile(test)))
    expect(await pathsOf(found, uses.value)).toEqual([[14, 13, 12, 7, 3]])
    const packages = answered(
      await found.run(found.compile(test.ends().follow('subject', 'package'))),
    )
    expect(packages.value).toMatchObject({ nodes: [1] })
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
    expect(await pathsOf(found, members.value)).toEqual([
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
