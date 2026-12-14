import { describe, expect, it } from 'vitest'

import { isObject } from '../../src/format/document.js'
import { readableText, factsSBOMReadable } from '../../src/format/readable.js'
import { FactsSBOMOverlays } from '../../src/overlay/overlay.js'
import {
  FACTS_SBOM_OVERLAYS,
  FACTS_SBOM_OVERLAY_DECLARATIONS,
  defineGraphOverlayRegistry,
} from '../../src/overlay/overlay-registry.js'
import { GRAPH_MAX_VALUE_DEPTH } from '../../src/overlay/overlay-records.js'
import { GraphOverlayError } from '../../src/overlay/overlay-forms.js'
import { GRAPH_MAX_DEPTH } from '../../src/util/i-json.js'
import {
  FAILUREACCESS,
  app,
  GUAVA,
  MODULE_A,
  dep,
  identity,
  mutualModules,
  newStore,
  pkg,
  reactor,
  unresolvedDep,
  replaced,
} from '../helpers/test-utils.js'
import { RECORD_EXAMPLE, RECORD_EXAMPLE_READABLE } from '../helpers/test-record-example.js'

import type { FactsSBOMReadable } from '../../src/format/readable.js'
import type { JsonValue } from '../../src/util/canonical-json.js'
import type { FactsSBOMStore } from '../../src/store/store.js'

const HOST = defineGraphOverlayRegistry({
  ...FACTS_SBOM_OVERLAY_DECLARATIONS,
  'example.advisory': { shared: true, value: { type: 'json' } },
  'example.affects': {
    subject: 'package',
    repeatable: true,
    value: { type: 'shared', name: 'example.advisory', value: { type: 'json' } },
  },
  'example.dev': {
    subject: 'group',
    repeatable: false,
    value: { type: 'json' },
  },
  'example.notes': {
    subject: 'producerPackage',
    repeatable: false,
    value: { type: 'json' },
  },
  'example.paths': { subject: 'use', repeatable: true, value: { type: 'string' } },
})

const ANY = defineGraphOverlayRegistry({
  ...FACTS_SBOM_OVERLAY_DECLARATIONS,
  'example.any': {
    subject: 'producer',
    repeatable: false,
    value: { type: 'json' },
  },
})

function readableOf(store: FactsSBOMStore<string>): Promise<FactsSBOMReadable> {
  return factsSBOMReadable(new FactsSBOMOverlays(store, FACTS_SBOM_OVERLAYS))
}

describe('factsSBOMReadable', () => {
  it('writes each node in place and numbers each workspace its own dependencies', async () => {
    expect(await readableOf(reactor(newStore()).store)).toEqual({
      spec: 'facts-sbom',
      encoding: 'readable',
      version: 1,
      producers: [
        {
          tool: 'maven',
          source: 'pom.xml',
          workspaces: [
            {
              root: 'org.example:parent',
              members: [
                { key: 'org.example:parent' },
                {
                  key: 'org.example:a',
                  package: { id: MODULE_A },
                  dependencyGroups: [
                    { name: 'main', direct: [1] },
                    { name: 'test', direct: [1] },
                  ],
                },
                {
                  key: 'org.example:b',
                  dependencyGroups: [{ name: 'main', direct: [1, 2] }],
                },
              ],
              dependencies: [
                { package: { id: FAILUREACCESS } },
                { package: { id: GUAVA }, dependsOn: [0] },
                { member: 'org.example:a' },
              ],
            },
          ],
        },
      ],
    })
  })

  it('writes a workspace under every producer that has it', async () => {
    const store = newStore()
    const { workspace } = reactor(store)
    store.add({
      kind: 'producer',
      tool: 'maven',
      source: 'other/pom.xml',
      workspaces: [workspace],
    })
    const { producers } = await readableOf(store)
    expect(producers.map(({ source }) => source)).toEqual([
      'other/pom.xml',
      'pom.xml',
    ])
    expect(producers[0]?.workspaces).toEqual(producers[1]?.workspaces)
  })

  it('writes a replacement by the workspace numbers of its dependencies', async () => {
    const [producer] = (await readableOf(replaced(newStore()).store)).producers
    expect(producer?.workspaces).toEqual([
      {
        root: 'app',
        members: [
          { key: 'app', dependencyGroups: [{ name: 'main', direct: [2] }] },
          {
            key: 'lib',
            dependencyGroups: [
              {
                name: 'main',
                direct: [2],
                replacements: [{ from: 1, to: 4 }],
              },
            ],
          },
        ],
        dependencies: [
          { package: { id: 'pkg:maven/x/c@1' } },
          { package: { id: 'pkg:maven/x/b' }, dependsOn: [0] },
          { package: { id: 'pkg:maven/x/a' }, dependsOn: [1] },
          { package: { id: 'pkg:maven/x/c@2' } },
          { package: { id: 'pkg:maven/x/b' }, dependsOn: [3] },
        ],
      },
    ])
  })

  it('writes a cycle of module dependencies by member keys', async () => {
    const { store } = await mutualModules(newStore(), '.')
    const [workspace] = (await readableOf(store)).producers[0]?.workspaces ?? []
    expect(workspace).toEqual({
      root: 'a',
      members: [
        { key: 'a', dependencyGroups: [{ name: 'main', direct: [0] }] },
        { key: 'b', dependencyGroups: [{ name: 'main', direct: [1] }] },
      ],
      dependencies: [{ member: 'b' }, { member: 'a' }],
    })
  })

  it('writes an unresolved dependency apart from a resolved one', async () => {
    const store = newStore()
    const k = store.add(pkg('k'))
    app(store, [store.add(dep(k))], {
      test: [store.add(unresolvedDep(k))],
    })
    const [written] = (await readableOf(store)).producers[0]?.workspaces ?? []
    expect(written?.dependencies).toEqual([
      { package: { id: 'k' } },
      { package: { id: 'k' }, unresolved: true },
    ])
  })

  it('writes the flags of a dependency beside what it lists, and of a group', async () => {
    const store = newStore()
    const k = store.add(dep(store.add(pkg('k'))))
    const more = store.add({ kind: 'dependency', package: store.add(pkg('m')), unresolved: true, incomplete: true, dependsOn: [k] })
    const main = store.add({ kind: 'dependencyGroup', name: 'main', unresolved: true, direct: [more] })
    const member = store.add({ kind: 'member', key: 'app', dependencyGroups: [main] })
    const workspace = store.add({ kind: 'workspace', root: member, members: [member] })
    store.add({ kind: 'producer', tool: 't', workspaces: [workspace] })
    const readable = await readableOf(store)
    const [written] = readable.producers[0]?.workspaces ?? []
    expect(written?.dependencies).toEqual([
      { package: { id: 'k' } },
      { package: { id: 'm' }, unresolved: true, incomplete: true, dependsOn: [0] },
    ])
    expect(written?.members[0]?.dependencyGroups).toEqual([{ name: 'main', unresolved: true, direct: [1] }])
    expect(readableText(readable)).toContain('{ "name": "main", "unresolved": true, "direct": [1] }')
  })

  it('writes a cycle of package dependencies by their numbers', async () => {
    const store = newStore()
    const x = store.add(pkg('x'))
    const y = store.add(pkg('y'))
    const batch = store.batch()
    const onX = batch.reserve()
    const onY = batch.reserve()
    batch.define(onX, dep(x, onY))
    batch.define(onY, dep(y, onX))
    app(batch, [onX])
    await batch.commit()
    const [written] = (await readableOf(store)).producers[0]?.workspaces ?? []
    expect(written?.dependencies).toEqual([
      { package: { id: 'y' }, dependsOn: [1] },
      { package: { id: 'x' }, dependsOn: [0] },
    ])
    expect(written?.members[0]?.dependencyGroups).toEqual([
      { name: 'main', direct: [1] },
    ])
  })

  it('writes each value on the object of its subject', async () => {
    const nodes = replaced(newStore())
    const { store, producer, workspace, lib, libMain, bOnC2, a, c2 } = nodes
    const overlays = new FactsSBOMOverlays(store, HOST)
    overlays.set('producer', [producer], { name: 'example-tool' })
    overlays.set('environment', [producer, workspace], { runtime: '1' })
    overlays.set('definedAt', [producer, workspace, lib], { file: 'lib/b' })
    overlays.set('definedAt', [producer, workspace, lib], { file: 'lib/a' })
    overlays.set('example.dev', [producer, workspace, lib, libMain], true)
    const use = [producer, workspace, lib, libMain, bOnC2]
    overlays.set('example.paths', use, 'z')
    overlays.set('example.paths', use, 'y')
    overlays.set('writtenAt', [producer, workspace, lib, bOnC2], {
      file: 'lock',
      start: 1,
    })
    overlays.set('example.notes', [producer, c2], 'pinned')
    overlays.set('example.affects', [a], { id: 'EX-1' })
    const readable = await factsSBOMReadable(overlays)
    const [written] = readable.producers
    const [writtenWorkspace] = written?.workspaces ?? []
    expect(written?.overlays).toEqual({ producer: { name: 'example-tool' } })
    const packages = (writtenWorkspace?.dependencies ?? []).flatMap(dependency =>
      'package' in dependency ? [dependency.package] : [],
    )
    expect(packages.filter(({ overlays }) => overlays)).toEqual([
      { id: 'pkg:maven/x/c@2', overlays: { example: { notes: 'pinned' } } },
    ])
    expect(readable.packages).toEqual([
      {
        package: { id: 'pkg:maven/x/a' },
        overlays: { example: { affects: [{ id: 'EX-1' }] } },
      },
    ])
    expect(writtenWorkspace?.overlays).toEqual({
      environment: { runtime: '1' },
    })
    expect(writtenWorkspace?.members[1]).toEqual({
      key: 'lib',
      dependencyGroups: [
        {
          name: 'main',
          direct: [2],
          replacements: [{ from: 1, to: 4 }],
          overlays: { example: { dev: true } },
          uses: [
            { dependency: 4, overlays: { example: { paths: ['y', 'z'] } } },
          ],
        },
      ],
      overlays: { definedAt: [{ file: 'lib/a' }, { file: 'lib/b' }] },
      dependencies: [
        {
          dependency: 4,
          overlays: { writtenAt: [{ file: 'lock', start: 1 }] },
        },
      ],
    })
  })

  it('leaves out the values of an overlay that is not written', async () => {
    const registry = defineGraphOverlayRegistry({
      ...FACTS_SBOM_OVERLAY_DECLARATIONS,
      'example.hidden': {
        subject: 'package',
        repeatable: false,
        value: { type: 'json' },
        written: false,
      },
    })
    const { store } = reactor(newStore())
    const overlays = new FactsSBOMOverlays(store, registry)
    const [first = -1] = (await store.numbering()).table('package')
    overlays.set('example.hidden', [first], 'kept in memory')
    const readable = await factsSBOMReadable(overlays)
    expect(overlays.get('example.hidden', [first])).toBe('kept in memory')
    expect(readable.packages).toBeUndefined()
    expect(readableText(readable)).not.toContain('kept in memory')
  })

  it('writes a shared value in full in every value that holds it', async () => {
    const { store, a, b, c1 } = replaced(newStore())
    const overlays = new FactsSBOMOverlays(store, HOST)
    for (const node of [a, b, c1]) {
      overlays.set('example.affects', [node], { id: 'EX-1' })
    }
    overlays.set('example.affects', [b], { id: 'EX-2' })
    const doc = await overlays.document()
    expect((doc.o ?? []).filter(record => record.n === 'example.advisory')).toEqual([
      expect.objectContaining({ e: [{ id: 'EX-1' }, { id: 'EX-2' }], u: 2 }),
    ])
    const loaded = await FactsSBOMOverlays.load(JSON.stringify(doc), identity, HOST)
    expect((await factsSBOMReadable(loaded)).packages).toEqual([
      {
        package: { id: 'pkg:maven/x/a' },
        overlays: { example: { affects: [{ id: 'EX-1' }] } },
      },
      {
        package: { id: 'pkg:maven/x/b' },
        overlays: { example: { affects: [{ id: 'EX-1' }, { id: 'EX-2' }] } },
      },
      {
        package: { id: 'pkg:maven/x/c@1' },
        overlays: { example: { affects: [{ id: 'EX-1' }] } },
      },
    ])
  })

  it('writes a loaded document as the store that wrote it', async () => {
    const { store, producer, workspace } = reactor(newStore())
    const overlays = new FactsSBOMOverlays(store, FACTS_SBOM_OVERLAYS)
    overlays.set('environment', [producer, workspace], { runtime: '1' })
    const loaded = await FactsSBOMOverlays.load(
      JSON.stringify(await overlays.document()),
      identity,
      FACTS_SBOM_OVERLAYS,
    )
    expect(await factsSBOMReadable(loaded)).toEqual(
      await factsSBOMReadable(overlays),
    )
  })

  it('writes a loaded document and values set since as the store that wrote it and set them', async () => {
    const { store, producer, workspace, app, lib, appMain, libMain, usesA, a, b } = replaced(newStore())
    const overlays = new FactsSBOMOverlays(store, HOST)
    overlays.set('producer', [producer], { name: 'x' })
    overlays.set('environment', [producer, workspace], { runtime: '1' })
    overlays.set('definedAt', [producer, workspace, app], { file: 'app' })
    overlays.set('declarations', [producer, workspace, app, usesA], { file: 'app' })
    overlays.set('example.dev', [producer, workspace, app, appMain], true)
    overlays.set('example.paths', [producer, workspace, app, appMain, usesA], 'p1')
    overlays.set('example.paths', [producer, workspace, lib, libMain, usesA], 'p2')
    overlays.set('example.notes', [producer, a], 'n1')
    overlays.set('example.affects', [b], { id: 'EX-1' })
    const loaded = await FactsSBOMOverlays.load(JSON.stringify(await overlays.document()), identity, HOST)
    const [before, after] = [await store.numbering(), await loaded.store.numbering()]
    const kinds = ['producer', 'workspace', 'member', 'dependencyGroup', 'dependency', 'package'] as const
    const loadedNode = (node: number): number => {
      for (const kind of kinds) {
        const at = before.table(kind).indexOf(node)
        if (at >= 0) {
          return after.table(kind)[at] ?? -1
        }
      }
      return -1
    }
    const change = (into: typeof overlays, nodeOf: (node: number) => number) => {
      into.set('example.paths', [producer, workspace, app, appMain, usesA].map(nodeOf), 'p3')
      into.set('example.notes', [producer, a].map(nodeOf), 'n2')
      into.set('example.dev', [producer, workspace, lib, libMain].map(nodeOf), false)
      into.set('example.affects', [a].map(nodeOf), { id: 'EX-2' })
    }
    change(overlays, node => node)
    change(loaded, loadedNode)
    const written = readableText(await factsSBOMReadable(overlays))
    expect(written).toContain('"p3"')
    expect(readableText(await factsSBOMReadable(loaded))).toBe(written)
  })

  it('reads a loaded document on until its values change', async () => {
    const { store, producer, workspace } = replaced(newStore())
    const overlays = new FactsSBOMOverlays(store, HOST)
    overlays.set('environment', [producer, workspace], { runtime: '1' })
    const changed = await FactsSBOMOverlays.load(JSON.stringify(await overlays.document()), identity, HOST)
    const [loadedProducer = -1] = (await changed.store.numbering()).table('producer')
    const text = await changed.writtenReadable()
    try {
      expect(await text.next(16)).not.toBeNull()
      changed.set('producer', [loadedProducer], { name: 'x' })
      await expect(text.next(16)).rejects.toThrow(/changed since the text began/)
    } finally {
      text.close()
    }
  })

  it('refuses a value of a subject the document does not have', async () => {
    const { store, producer, workspace, app, appMain, bOnC2 } = replaced(
      newStore(),
    )
    const overlays = new FactsSBOMOverlays(store, HOST)
    const use = [producer, workspace, app, appMain, bOnC2]
    overlays.set('example.paths', use, 'x')
    await expect(factsSBOMReadable(overlays)).rejects.toThrow(
      /example.paths has 1 values for subjects the document has no use for/,
    )
  })
})

describe('the spec', () => {
  it('gives §10 the readable form its text has', async () => {
    const overlays = await FactsSBOMOverlays.load(
      RECORD_EXAMPLE,
      identity,
      FACTS_SBOM_OVERLAYS,
    )
    expect(readableText(await factsSBOMReadable(overlays))).toBe(RECORD_EXAMPLE_READABLE)
  })
})

describe('readableText', () => {
  it('writes values with their members in code-unit order', async () => {
    const { store, producer, workspace, app } = replaced(newStore())
    const overlays = new FactsSBOMOverlays(store, defineGraphOverlayRegistry({
      ...FACTS_SBOM_OVERLAY_DECLARATIONS,
      '9': { subject: 'producer', repeatable: false, value: { type: 'json' } },
      '10': { subject: 'producer', repeatable: false, value: { type: 'json' } },
    }))
    overlays.set('9', [producer], 'nine')
    overlays.set('10', [producer], 'ten')
    overlays.set('environment', [producer, workspace], { zeta: '1', alpha: '2' })
    overlays.set('definedAt', [producer, workspace, app], {
      start: 1,
      file: 'app',
    })
    const text = readableText(await factsSBOMReadable(overlays))
    expect(text).toContain('"overlays": { "10": "ten", "9": "nine" }')
    expect(text).toContain('{ "environment": { "alpha": "2", "zeta": "1" } }')
    expect(text).toContain('[{ "file": "app", "start": 1 }]')
    const loaded = await FactsSBOMOverlays.load(
      JSON.stringify(await overlays.document()),
      identity,
      overlays.registry,
    )
    expect(readableText(await factsSBOMReadable(loaded))).toBe(text)
  })

  it('writes overlays named like object members', async () => {
    const { store, producer } = replaced(newStore())
    const overlays = new FactsSBOMOverlays(store, defineGraphOverlayRegistry({
      ...FACTS_SBOM_OVERLAY_DECLARATIONS,
      ['__proto__']: {
        subject: 'producer',
        repeatable: false,
        value: { type: 'json' },
      },
      constructor: { subject: 'producer', repeatable: false, value: { type: 'json' } },
    }))
    overlays.set('__proto__', [producer], 'prototype')
    overlays.set('constructor', [producer], 'made')
    const readable = await factsSBOMReadable(overlays)
    const written = readable.producers[0]?.overlays ?? {}
    expect(Object.entries(written)).toEqual([
      ['__proto__', 'prototype'],
      ['constructor', 'made'],
    ])
    expect(readableText(readable)).toContain(
      '"overlays": { "__proto__": "prototype", "constructor": "made" }',
    )
  })

  it('groups overlays in namespaces named like object members', async () => {
    const { store, producer } = replaced(newStore())
    const overlays = new FactsSBOMOverlays(store, defineGraphOverlayRegistry({
      ...FACTS_SBOM_OVERLAY_DECLARATIONS,
      '__proto__.a': { subject: 'producer', repeatable: false, value: { type: 'json' } },
      'toString.b': { subject: 'producer', repeatable: false, value: { type: 'json' } },
    }))
    overlays.set('__proto__.a', [producer], 'x')
    overlays.set('toString.b', [producer], 'y')
    const written = (await factsSBOMReadable(overlays)).producers[0]?.overlays ?? {}
    expect(Object.entries(written)).toEqual([
      ['__proto__', { a: 'x' }],
      ['toString', { b: 'y' }],
    ])
    expect(Object.getPrototypeOf(written)).toBe(Object.prototype)
  })

  it('refuses a registry naming an overlay as the namespace of another', async () => {
    const { store, producer, workspace } = replaced(newStore())
    const overlays = new FactsSBOMOverlays(store, defineGraphOverlayRegistry({
      ...FACTS_SBOM_OVERLAY_DECLARATIONS,
      'producer.notes': { subject: 'workspace', repeatable: false, value: { type: 'json' } },
    }))
    overlays.set('producer.notes', [producer, workspace], 'y')
    await expect(factsSBOMReadable(overlays)).rejects.toThrow(
      /Overlay producer is named as the namespace of producer.notes/,
    )
  })

  it('reads on past a refused change to its values, but not past a kept one', async () => {
    const { store, producer, workspace } = replaced(newStore())
    const other = store.add({ kind: 'producer', tool: 'other', workspaces: [workspace] })
    const overlays = new FactsSBOMOverlays(store, ANY)
    overlays.set('example.any', [producer], 'x')
    const text = await overlays.writtenReadable()
    try {
      expect(await text.next(16)).not.toBeNull()
      expect(() => overlays.set('example.any', [workspace], 'y')).toThrow()
      expect(await text.next(16)).not.toBeNull()
      overlays.set('example.any', [other], 'y')
      await expect(text.next(16)).rejects.toThrow(/changed since the text began/)
    } finally {
      text.close()
    }
  })

  it('writes a value as deep as values nest, and refuses a deeper one', async () => {
    const { store, producer } = replaced(newStore())
    const overlays = new FactsSBOMOverlays(store, ANY)
    const nested = (depth: number) => {
      let deep: JsonValue = 1
      for (let level = 0; level < depth; level++) {
        deep = level % 2 ? { a: deep } : [deep]
      }
      return deep
    }
    overlays.set('example.any', [producer], nested(GRAPH_MAX_VALUE_DEPTH))
    const text = readableText(await factsSBOMReadable(overlays))
    const parsed: FactsSBOMReadable = JSON.parse(text)
    const example = parsed.producers[0]?.overlays?.['example']
    let read = isObject(example) ? example['any'] : undefined
    for (let level = 0; level < GRAPH_MAX_VALUE_DEPTH; level++) {
      read = Array.isArray(read) ? read[0] : isObject(read) ? read['a'] : read
    }
    expect(read).toBe(1)
    expect(() => overlays.set('example.any', [producer], nested(GRAPH_MAX_VALUE_DEPTH + 1))).toThrow(
      new GraphOverlayError('O3', 'example.any', `has a value nesting deeper than ${GRAPH_MAX_VALUE_DEPTH}`),
    )
  })

  it('lays out a readable form as deep as the limit, and refuses one deeper', () => {
    // The root, producers, a producer and its overlays hold the value.
    const nested = (depth: number): FactsSBOMReadable => {
      let deep: JsonValue = 1
      for (let level = 4; level < depth; level++) {
        deep = [deep]
      }
      const producers = [{ tool: 'example', workspaces: [], overlays: { deep } }]
      return { spec: 'facts-sbom', encoding: 'readable', version: 1, producers }
    }
    expect(() => readableText(nested(GRAPH_MAX_DEPTH))).not.toThrow()
    expect(() => readableText(nested(GRAPH_MAX_DEPTH + 1))).toThrow(
      new TypeError(`A readable form nests deeper than ${GRAPH_MAX_DEPTH}`),
    )
  })

  it('refuses a readable form that is not I-JSON, or not JSON', () => {
    const readable = (tool: string): FactsSBOMReadable => ({
      spec: 'facts-sbom',
      encoding: 'readable',
      version: 1,
      producers: [{ tool, workspaces: [] }],
    })
    expect(() => readableText(readable('\ud800'))).toThrow(new TypeError('A string that has a lone surrogate is not I-JSON'))
    expect(() => readableText(readable('\ufffe'))).toThrow(new TypeError('A string that has noncharacter U+FFFE is not I-JSON'))
    const valued = (value: JsonValue): FactsSBOMReadable => ({
      spec: 'facts-sbom',
      encoding: 'readable',
      version: 1,
      producers: [{ tool: 'example', workspaces: [], overlays: { value } }],
    })
    expect(() => readableText(valued(Number.NaN))).toThrow(new TypeError('NaN is not a JSON number'))
  })

  it('writes an empty list or object as one, however deep', async () => {
    const { store, producer } = replaced(newStore())
    const overlays = new FactsSBOMOverlays(store, ANY)
    let deep: JsonValue = { list: [], object: {} }
    for (let level = 0; level < 40; level++) {
      deep = { a: deep }
    }
    overlays.set('example.any', [producer], deep)
    const text = readableText(await factsSBOMReadable(overlays))
    expect(text).toMatch(/"list": \[\]/)
    expect(text).toMatch(/"object": \{\}/)
  })

  it('counts the comma after a value in its line', () => {
    const id = 'a'.repeat(41)
    const lines = readableText({
      spec: 'facts-sbom',
      encoding: 'readable',
      version: 1,
      producers: [
        {
          tool: 'example',
          workspaces: [
            {
              root: 'app',
              members: [{ key: 'app' }],
              dependencies: [{ package: { id } }, { package: { id: 'b' } }],
            },
          ],
        },
      ],
    }).split('\n')
    expect(Math.max(...lines.map(line => line.length))).toBeLessThanOrEqual(80)
  })

  it('writes each object and list on one line where it fits', () => {
    const text = readableText({
      spec: 'facts-sbom',
      encoding: 'readable',
      version: 1,
      producers: [
        {
          tool: 'example',
          workspaces: [
            {
              root: 'app',
              members: [
                { key: 'app', dependencyGroups: [{ name: 'main', direct: [0] }] },
              ],
              dependencies: [{ package: { id: 'a'.repeat(80) } }],
            },
          ],
        },
      ],
    })
    expect(text).toBe(
      [
        '{',
        '  "spec": "facts-sbom",',
        '  "encoding": "readable",',
        '  "version": 1,',
        '  "producers": [',
        '    {',
        '      "tool": "example",',
        '      "workspaces": [',
        '        {',
        '          "root": "app",',
        '          "members": [',
        '            {',
        '              "key": "app",',
        '              "dependencyGroups": [{ "name": "main", "direct": [0] }]',
        '            }',
        '          ],',
        '          "dependencies": [',
        '            {',
        '              "package": {',
        `                "id": "${'a'.repeat(80)}"`,
        '              }',
        '            }',
        '          ]',
        '        }',
        '      ]',
        '    }',
        '  ]',
        '}',
        '',
      ].join('\n'),
    )
    expect(JSON.parse(text)).toBeTruthy()
  })
})
