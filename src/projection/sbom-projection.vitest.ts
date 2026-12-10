import { describe, expect, it } from 'vitest'

import { build as composition } from '../../examples/composition/build.js'
import { build as replacement } from '../../examples/replacement/build.js'
import { build as workspaceModules } from '../../examples/workspace-modules/build.js'
import { RichSBOMOverlays } from '../overlay/overlay.js'
import { RICH_SBOM_OVERLAYS } from '../overlay/overlay-registry.js'
import { GraphBudgetError } from '../overlay/subject-index.js'
import { referenceProjection, workspaceSubjects } from '../testing/test-export-reference.js'
import { dep, identity, moduleDep, newStore, pkg, reactor } from '../testing/test-utils.js'
import { projectSBOM, projectSBOMs } from './sbom-projection.js'

import type { RichSBOMOverlayValues } from '../overlay/overlay-registry.js'
import type { ReferenceProjection } from '../testing/test-export-reference.js'
import type { SBOMProjection } from './sbom-projection.js'

function named(
  overlays: RichSBOMOverlays<string, RichSBOMOverlayValues>,
  { records }: SBOMProjection,
): ReferenceProjection {
  const name = (node: number) => {
    const stored = overlays.store.readStored(node)
    return stored.kind === 'package' ? stored.id : stored.kind === 'member' ? stored.key : ''
  }
  return {
    root: name(records[0]?.node ?? -1),
    components: new Map(
      records.map(({ node, dependsOn, unknown }) => [
        name(node),
        { dependsOn: dependsOn && new Set(Array.from(dependsOn, name)), unknown },
      ]),
    ),
  }
}

describe('projectSBOMs', () => {
  it('projects each workspace as the reference does', async () => {
    for (const build of [composition, replacement, workspaceModules]) {
      const doc = await (await build()).document()
      const overlays = await RichSBOMOverlays.load(doc, identity, RICH_SBOM_OVERLAYS)
      const numbering = await overlays.store.documentNumbering()
      const subjects = workspaceSubjects(doc)
      const projections: SBOMProjection[] = []
      for (const producer of new Set(subjects.map(([at]) => at))) {
        projections.push(...(await projectSBOMs(overlays, numbering.node(producer))))
      }
      expect(projections.map(projection => named(overlays, projection))).toEqual(
        subjects.map(([, workspace]) => referenceProjection(doc, workspace)),
      )
    }
  })

  it('lists the root first, and the files that define members and write dependencies', async () => {
    const { store, producer, workspace, a, usesGuava, guava, aPackage, parent } = reactor(newStore())
    const overlays = new RichSBOMOverlays(store, RICH_SBOM_OVERLAYS)
    overlays.state('definedAt', [producer, workspace, a], { file: 'a/pom.xml' })
    overlays.state('writtenAt', [producer, workspace, a, usesGuava], { file: 'a.lock' })
    const { records } = await projectSBOM(overlays, producer, workspace)
    expect(records[0]?.node).toBe(parent)
    const files = new Map(records.map(({ node, files }) => [node, [...files]]))
    expect(files.get(aPackage)).toEqual(['a/pom.xml'])
    expect(files.get(guava)).toEqual(['a.lock'])
  })

  it('refuses a module dependency on a member outside the workspace (W3b)', async () => {
    const store = newStore()
    const other = store.add({ kind: 'member', key: 'other' })
    const main = store.add({ kind: 'dependencyGroup', name: 'main', direct: [store.add(moduleDep(other))] })
    const app = store.add({ kind: 'member', key: 'app', dependencyGroups: [main] })
    const workspace = store.add({ kind: 'workspace', root: app, members: [app] })
    const producer = store.add({ kind: 'producer', tool: 't', workspaces: [workspace] })
    await expect(projectSBOMs(new RichSBOMOverlays(store, RICH_SBOM_OVERLAYS), producer)).rejects.toMatchObject({
      rule: 'W3b',
    })
  })

  it('charges reading a shared group for each member that lists it', async () => {
    const store = newStore()
    const direct = Array.from({ length: 100 }, (_, at) => store.add(dep(store.add(pkg(`p${at}@1`)))))
    const main = store.add({ kind: 'dependencyGroup', name: 'main', direct })
    const members = Array.from({ length: 100 }, (_, at) =>
      store.add({ kind: 'member', key: `m${at}`, dependencyGroups: [main] }),
    )
    const [root] = members
    if (root === undefined) {
      throw new Error('No member')
    }
    const workspace = store.add({ kind: 'workspace', root, members })
    const producer = store.add({ kind: 'producer', tool: 't', workspaces: [workspace] })
    await expect(
      projectSBOMs(new RichSBOMOverlays(store, RICH_SBOM_OVERLAYS), producer, { treeBudget: 5000 }),
    ).rejects.toBeInstanceOf(GraphBudgetError)
  })
})
