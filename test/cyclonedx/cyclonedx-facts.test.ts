import { describe, expect, it } from 'vitest'

import { CycloneDXError } from '@socketsecurity/micrograph/cyclonedx-bom'
import { factCycloneDX } from '@socketsecurity/micrograph/cyclonedx-facts'
import { importMicroSBOM } from '@socketsecurity/micrograph/fact-document'
import { microSBOMBuilder } from '@socketsecurity/micrograph/micro-sbom-facts'

import { cycloneDX16Errors } from '../helpers/test-cyclonedx-schema.js'

import type { CycloneDXJsonObject } from '@socketsecurity/micrograph/cyclonedx-bom'
import type { FactCycloneDXOptions } from '@socketsecurity/micrograph/cyclonedx-facts'
import type { MicroSBOMDocument } from '@socketsecurity/micrograph/fact-document'

const FIELDS: FactCycloneDXOptions = {
  package: ({ id }) => ({ type: 'library', name: id }),
  member: ({ key }) => ({ type: 'application', name: key }),
}

// §10's example.
const REACTOR =
  '{"spec":"micro-sbom","version":1,"w":["main","maven","org.example:a","org.example:b","org.example:parent","pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar","pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar","pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar","pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar","pkg:maven/org.example/a@1.0","pom.xml","test"],"s":["a/pom.xml"],"f":{"d":"03114124","i":"00110544","m":"02","n":"01100b","p":"1.456778","r":"043"},"g":[{"t":"1","s":"a","m":"000211","r":"04","p":"029","g":"000201110","declaredAt":["024",{"end":["","Z1"],"file":"0","start":["","Uc"]}],"definedAt":["000211",{"file":[0,"b/pom.xml","pom.xml"]}],"environment":["0",["2",["java","maven"],["21.0.3","3.9.9"]]],"generatedBy":["",{"name":["example-tool"],"version":["",["1.0.0"]]}]}]}'

const GUAVA = 'pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar'
const ACCESS_1 = 'pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar'
const ACCESS_2 = 'pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar'
const JIMFS = 'pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar'
const A = 'pkg:maven/org.example/a@1.0'

async function exported(document: MicroSBOMDocument, graph = 0): Promise<CycloneDXJsonObject[]> {
  const boms = await factCycloneDX(document, graph, FIELDS)
  expect(boms.flatMap(cycloneDX16Errors)).toEqual([])
  return boms
}

async function refused(document: MicroSBOMDocument): Promise<string | undefined> {
  const error: unknown = await factCycloneDX(document, 0, FIELDS).then(
    () => undefined,
    (thrown: unknown) => thrown,
  )
  return error instanceof CycloneDXError ? error.rule : undefined
}

function library(ref: string): CycloneDXJsonObject {
  return { type: 'library', name: ref, 'bom-ref': ref }
}

describe('CycloneDX export of facts', () => {
  it('writes a workspace as a BOM of its root, its packages and members', async () => {
    expect(await exported(await importMicroSBOM(REACTOR))).toEqual([
      {
        $schema: 'http://cyclonedx.org/schema/bom-1.6.schema.json',
        bomFormat: 'CycloneDX',
        specVersion: '1.6',
        metadata: {
          tools: { components: [{ type: 'application', name: 'example-tool', version: '1.0.0' }] },
          component: {
            type: 'application',
            name: 'org.example:parent',
            'bom-ref': 'org.example:parent',
            evidence: { occurrences: [{ location: 'pom.xml' }] },
          },
        },
        components: [
          {
            type: 'application',
            name: 'org.example:b',
            'bom-ref': 'org.example:b',
            evidence: { occurrences: [{ location: 'b/pom.xml' }] },
          },
          library(ACCESS_1),
          library(ACCESS_2),
          library(GUAVA),
          library(JIMFS),
          { ...library(A), evidence: { occurrences: [{ location: 'a/pom.xml' }] } },
        ],
        dependencies: [
          { ref: 'org.example:b', dependsOn: [JIMFS, A] },
          { ref: 'org.example:parent' },
          { ref: ACCESS_1 },
          { ref: ACCESS_2 },
          { ref: GUAVA, dependsOn: [ACCESS_1, ACCESS_2] },
          { ref: JIMFS, dependsOn: [GUAVA] },
          { ref: A, dependsOn: [GUAVA] },
        ],
        compositions: [
          {
            aggregate: 'complete',
            dependencies: ['org.example:b', 'org.example:parent', ACCESS_1, ACCESS_2, GUAVA, JIMFS, A],
          },
        ],
      },
    ])
  })

  it('gives the host each component by its workspace', async () => {
    const seen: string[] = []
    await factCycloneDX(await importMicroSBOM(REACTOR), 0, {
      package: ({ graph, workspace, id }) => {
        seen.push(`${graph}/${workspace} package ${id}`)
        return { type: 'library', name: id, version: '1', purl: id }
      },
      member: ({ graph, workspace, key }) => {
        seen.push(`${graph}/${workspace} member ${key}`)
        return { type: 'application', name: key }
      },
    })
    expect(seen.sort()).toEqual([
      '0/0 member org.example:b',
      '0/0 member org.example:parent',
      ...[ACCESS_1, ACCESS_2, GUAVA, JIMFS, A].map((id) => `0/0 package ${id}`),
    ])
  })

  it('states each completeness as a composition and leaves out an entry it cannot state', async () => {
    const b = microSBOMBuilder()
    const workspace = b.producer({ tool: 'example' }).workspace()
    const listed = workspace.dependency('listed@1').dependsOn(workspace.dependency('below@1')).unresolved().incomplete()
    const unknown = workspace.dependency('unknown@1').unresolved()
    workspace.member('app').root().group('main').direct(listed, unknown).unresolved()
    await workspace.commit()
    const [bom] = await exported(await b.finish())
    expect(bom).toMatchObject({
      dependencies: [
        { ref: 'app', dependsOn: ['listed@1', 'unknown@1'] },
        { ref: 'below@1' },
        { ref: 'listed@1', dependsOn: ['below@1'] },
      ],
      compositions: [
        { aggregate: 'complete', dependencies: ['below@1'] },
        { aggregate: 'unknown', dependencies: ['app', 'unknown@1'] },
        { aggregate: 'incomplete', dependencies: ['listed@1'] },
      ],
    })
  })

  it('collapses groups and replacements into one entry per package', async () => {
    const b = microSBOMBuilder()
    const workspace = b.producer({ tool: 'example' }).workspace()
    const app = workspace.member('app').root()
    const shared = (below: string) => workspace.dependency('shared@1').dependsOn(workspace.dependency(below))
    app.group('main').direct(workspace.dependency('top@1').dependsOn(shared('old@1')))
    app.group('test').direct(workspace.dependency('top@1').dependsOn(shared('new@1')))
    await workspace.commit()
    const [bom] = await exported(await b.finish())
    expect(bom?.['dependencies']).toEqual([
      { ref: 'app', dependsOn: ['top@1'] },
      { ref: 'new@1' },
      { ref: 'old@1' },
      { ref: 'shared@1', dependsOn: ['new@1', 'old@1'] },
      { ref: 'top@1', dependsOn: ['shared@1'] },
    ])
  })

  it('writes one BOM per workspace, of the graph asked for', async () => {
    const b = microSBOMBuilder()
    const producer = b.producer({ tool: 'example', generatedBy: { name: 'example-host' } })
    for (const key of ['app', 'tool']) {
      const workspace = producer.workspace()
      workspace.member(key).root().group('main').direct(workspace.dependency(`${key}-lib@1`))
      await workspace.commit()
    }
    const other = b.producer({ tool: 'other' }).workspace()
    other.member('other').root()
    await other.commit()
    const document = await b.finish()
    const graphs = await Promise.all([0, 1].map((graph) => exported(document, graph)))
    const roots = graphs.map((boms) => boms.map((bom) => JSON.stringify(bom['metadata'])))
    const tools = { components: [{ type: 'application', name: 'example-host' }] }
    const metadata = [
      { tools, component: { type: 'application', 'bom-ref': 'app', name: 'app' } },
      { tools, component: { type: 'application', 'bom-ref': 'tool', name: 'tool' } },
      { component: { type: 'application', 'bom-ref': 'other', name: 'other' } },
    ]
    expect(roots.flat().sort()).toEqual(metadata.map((each) => JSON.stringify(each)).sort())
    await expect(factCycloneDX(document, 2, FIELDS)).rejects.toThrow(RangeError)
  })

  it('writes no metadata.component for a workspace without one root', async () => {
    const b = microSBOMBuilder()
    const workspace = b.producer({ tool: 'example' }).workspace()
    workspace.member('app').root().group('main').direct(workspace.dependency('lib@1'))
    workspace.member('tool').root()
    await workspace.commit()
    const [bom] = await exported(await b.finish())
    expect(bom?.['metadata']).toBeUndefined()
    expect(bom?.['components']).toEqual([
      { type: 'application', name: 'app', 'bom-ref': 'app' },
      library('lib@1'),
      { type: 'application', name: 'tool', 'bom-ref': 'tool' },
    ])
  })

  it('refuses a ref a BOM cannot hold', async () => {
    for (const id of ['', 'urn:cdx:lib']) {
      const b = microSBOMBuilder()
      const workspace = b.producer({ tool: 'example' }).workspace()
      workspace.member('app').root().group('main').direct(workspace.dependency(id))
      await workspace.commit()
      expect(await refused(await b.finish())).toBe('invalidRef')
    }
    const b = microSBOMBuilder()
    const workspace = b.producer({ tool: 'example' }).workspace()
    workspace.member('app').root().group('main').direct(workspace.dependency('lib'))
    workspace.member('lib')
    await workspace.commit()
    expect(await refused(await b.finish())).toBe('duplicateBomRef')
  })

  it('refuses a graph read from a BOM', async () => {
    const b = microSBOMBuilder()
    const producer = b.producer({ tool: 'cyclonedx' })
    const workspace = producer.workspace()
    workspace.member('app').root()
    await workspace.commit()
    b.state.cyclonedx.bom(producer, { bomFormat: 'CycloneDX' })
    expect(await refused(await b.finish())).toBe('readBom')
  })
})
