import { describe, expect, it } from 'vitest'

import { engine } from '../../src/engine/engine.js'
import { MICRO_SBOM_BUILT_INS } from '../../src/format/micro-sbom-built-ins.js'
import { MICRO_SBOM_SPEC, isObject } from '../../src/format/document.js'
import { microSBOMMacrograph } from '../../src/format/macrograph.js'
import { MicroSBOMMacrographError, importMicroSBOM } from '../../src/format/micro-sbom-import.js'
import { GraphTextError } from '../../src/graph/graph-errors.js'
import { nativeOverlayRegistries } from '../../src/overlay/document-overlays.js'
import { MicroSBOMOverlays } from '../../src/overlay/overlay.js'
import { GraphOverlayError } from '../../src/overlay/overlay-forms.js'
import { MICRO_SBOM_OVERLAYS } from '../../src/overlay/overlay-registry.js'
import { GraphTreeMeter, MicroSBOMBudgetError } from '../../src/overlay/subject-index.js'
import { MicroSBOMRecordError } from '../../src/store/store.js'
import { build as workspaceModules } from '../../examples/workspace-modules/build.js'
import {
  GENERATED_REGISTRY,
  exportedText,
  generatedDocuments,
  twoProducers,
  withValues,
} from '../helpers/test-generated-values.js'
import { identity } from '../helpers/test-utils.js'
import { macrographDeclarations } from '../helpers/test-declarations.js'

import type {
  MicroSBOMMacrograph,
  MicroSBOMMacrographWorkspace,
} from '../../src/format/macrograph.js'
import type { GeneratedValues } from '../helpers/test-generated-values.js'

type Overlays = MicroSBOMOverlays<string, GeneratedValues>

function imported(text: string, dropUnknown = false): Promise<Overlays> {
  return importMicroSBOM(text, identity, GENERATED_REGISTRY, { dropUnknown })
}

type ErrorClass =
  | typeof MicroSBOMRecordError
  | typeof GraphOverlayError
  | typeof MicroSBOMMacrographError

async function refusal(text: string): Promise<unknown> {
  try {
    await imported(text)
  } catch (error) {
    return error
  }
  throw new Error('The macrograph was read')
}

async function* piecesOf(bytes: Uint8Array, size: number): AsyncGenerator<Uint8Array> {
  for (let at = 0; at < bytes.length; at += size) {
    yield bytes.slice(at, at + size)
  }
}

async function outcomeOf(text: string | AsyncIterable<Uint8Array>): Promise<string> {
  try {
    return await asMicrograph(await importMicroSBOM(text, identity, GENERATED_REGISTRY))
  } catch (error) {
    return error instanceof Error ? `${error.constructor.name}: ${error.message}` : String(error)
  }
}

function asMicrograph(overlays: Overlays): Promise<string> {
  return exportedText(overlays, { encoding: 'micrograph' })
}

function asMacrograph(overlays: Overlays): Promise<string> {
  return exportedText(overlays, { encoding: 'macrograph' })
}

async function expectRoundTrip(overlays: Overlays): Promise<string> {
  const micrograph = await asMicrograph(overlays)
  const macrograph = await asMacrograph(overlays)
  const back = await imported(macrograph)
  expect(await asMicrograph(back)).toBe(micrograph)
  expect(await asMacrograph(back)).toBe(macrograph)
  return micrograph
}

function reordered(value: unknown): unknown {
  if (Array.isArray(value)) {
    const elements: unknown[] = value
    return elements.map(reordered)
  }
  if (!isObject(value)) {
    return value
  }
  const entries = Object.entries(value).reverse()
  return Object.fromEntries(entries.map(([name, member]) => [name, reordered(member)]))
}

async function modules(): Promise<MicroSBOMMacrograph> {
  const built = await workspaceModules()
  return microSBOMMacrograph(
    await MicroSBOMOverlays.load(JSON.stringify(await built.document()), identity, GENERATED_REGISTRY),
  )
}

function withWorkspace(
  macrograph: MicroSBOMMacrograph,
  change: (workspace: MicroSBOMMacrographWorkspace) => unknown,
): string {
  const [producer] = macrograph.producers
  const [workspace] = producer?.workspaces ?? []
  if (!producer || !workspace) {
    throw new Error('The example has no workspace')
  }
  return declared({
    ...macrograph,
    producers: [{ ...producer, workspaces: [change(workspace)] }],
  })
}

function declared(
  macrograph: Record<string, unknown>,
  named: unknown = macrograph,
): string {
  const names = new Set<string>()
  const walk = (value: unknown): void => {
    if (Array.isArray(value)) {
      value.forEach(walk)
    } else if (isObject(value)) {
      for (const [key, member] of Object.entries(value)) {
        if (key === 'overlays' && isObject(member)) {
          for (const [name, held] of Object.entries(member)) {
            names.add(name)
            for (const inner of isObject(held) ? Object.keys(held) : []) {
              names.add(`${name}.${inner}`)
            }
          }
        }
        walk(member)
      }
    }
  }
  walk(named)
  const declarations = macrographDeclarations(GENERATED_REGISTRY, names)
  return JSON.stringify(
    declarations.length ? { ...macrograph, declarations } : macrograph,
  )
}

function packageObjects(producer: unknown): Record<string, unknown>[] {
  const found: Record<string, unknown>[] = []
  const add = (value: unknown) => {
    if (isObject(value)) {
      found.push(value)
    }
  }
  const workspaces = isObject(producer) ? producer['workspaces'] : undefined
  for (const workspace of Array.isArray(workspaces) ? workspaces : []) {
    const { members, dependencies } = isObject(workspace) ? workspace : {}
    for (const member of Array.isArray(members) ? members : []) {
      add(isObject(member) ? member['package'] : undefined)
    }
    for (const dependency of Array.isArray(dependencies) ? dependencies : []) {
      add(isObject(dependency) ? dependency['package'] : undefined)
    }
  }
  return found
}

function listOf(value: unknown): unknown[] {
  return Array.isArray(value) ? value : []
}

function objectsOf(value: unknown): Record<string, unknown>[] {
  return listOf(value).filter(isObject)
}

// Lists producers, packages and each workspace's dependencies last to first.
function reversed(macrograph: Record<string, unknown>): Record<string, unknown> {
  const producers = objectsOf(macrograph['producers']).reverse()
  producers.forEach(reverseDependencies)
  const packages = objectsOf(macrograph['packages']).reverse()
  return { ...macrograph, producers, ...(packages.length ? { packages } : {}) }
}

// Lists each of a producer's workspace's dependencies last to first,
// renumbering what names a dependency and moving producer package values to
// the first object of their package.
function reverseDependencies(producer: Record<string, unknown>): void {
  for (const workspace of objectsOf(producer['workspaces'])) {
    const dependencies = objectsOf(workspace['dependencies']).reverse()
    const at = (index: unknown) => (typeof index === 'number' ? dependencies.length - 1 - index : index)
    const ascending = (values: unknown) => listOf(values).map(at).sort((x, y) => Number(x) - Number(y))
    const byDependency = (values: unknown) =>
      objectsOf(values)
        .map(value => ({ ...value, dependency: at(value['dependency']) }))
        .sort((x, y) => Number(x['dependency']) - Number(y['dependency']))
    const renumbered = (object: Record<string, unknown>, name: string, by: (values: unknown) => unknown[]) => {
      if (name in object) {
        object[name] = by(object[name])
      }
    }
    workspace['dependencies'] = dependencies
    renumbered(workspace, 'unreached', ascending)
    for (const dependency of dependencies) {
      renumbered(dependency, 'dependsOn', ascending)
    }
    for (const member of objectsOf(workspace['members'])) {
      renumbered(member, 'dependencies', byDependency)
      for (const group of objectsOf(member['dependencyGroups'])) {
        renumbered(group, 'direct', values => listOf(values).map(at))
        renumbered(group, 'uses', byDependency)
        renumbered(group, 'replacements', values =>
          objectsOf(values)
            .map(pair => ({ from: at(pair['from']), to: at(pair['to']) }))
            .sort((x, y) => Number(x.from) - Number(y.from)),
        )
      }
    }
  }
  const first = new Map<unknown, Record<string, unknown>>()
  for (const pkg of packageObjects(producer)) {
    const earlier = first.get(pkg['id'])
    if (!earlier) {
      first.set(pkg['id'], pkg)
      continue
    }
    for (const name of ['overlays', 'claims']) {
      if (name in pkg) {
        earlier[name] = pkg[name]
        delete pkg[name]
      }
    }
  }
}

function movesToSecond(macrograph: Record<string, unknown>): boolean {
  const producers = macrograph['producers']
  for (const producer of Array.isArray(producers) ? producers : []) {
    const first = new Map<unknown, Record<string, unknown>>()
    for (const pkg of packageObjects(producer)) {
      const earlier = first.get(pkg['id'])
      if (!earlier) {
        first.set(pkg['id'], pkg)
      } else if (earlier['overlays'] !== undefined) {
        pkg['overlays'] = earlier['overlays']
        delete earlier['overlays']
        return true
      }
    }
  }
  return false
}

describe('importMicroSBOM', () => {
  it('reads a micrograph as MicroSBOMOverlays.load does', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 1)
    const micrograph = await asMicrograph(overlays)
    const back = await imported(micrograph)
    expect(await asMicrograph(back)).toBe(micrograph)
  })

  it('reads generated documents back from their macrographs', async () => {
    const docs = await generatedDocuments(30)
    const micrographs = docs.map(doc => JSON.stringify(doc)).join('')
    for (const part of [
      '"incomplete":true',
      '"unreached":',
      '"replacement"',
      '"member":',
    ]) {
      expect(micrographs).toContain(part)
    }
    expect(docs.flat()).toContainEqual(
      expect.objectContaining({ type: 'dependency', unresolved: true, dependsOn: expect.any(Array) }),
    )
    expect(docs.flat()).toContainEqual(expect.objectContaining({ type: 'dependencyGroup', unresolved: true }))
    const written: string[] = []
    for (const [at, doc] of docs.entries()) {
      written.push(await expectRoundTrip(await withValues(doc, at + 1)))
    }
    // A shared type's space, and chunk trees of values and of a record's own lists.
    for (const name of [
      'test.note',
      'test.lists/lines/value/chunk',
      'test.lists/lines//entries/chunk',
      'test.use//entries/chunk',
    ]) {
      expect(written.join('')).toContain(`"n":"${name}"`)
    }
  })

  it('reads back a module dependency whose list may not be all', async () => {
    const text = JSON.stringify({
      spec: 'micro-sbom',
      version: 1,
      d: [{ m: 0 }, { m: 0, u: true }, { i: true, m: 0, u: true }],
      m: [{ k: 'app' }],
      w: [{ m: [0], r: 0, u: [0, 1, 2] }],
      p: [{ t: 'npm', w: [0] }],
    })
    const micrograph = await expectRoundTrip(await MicroSBOMOverlays.load(text, identity, GENERATED_REGISTRY))
    expect(micrograph).toBe(text)
    const macrograph = await asMacrograph(await imported(text))
    expect(macrograph).toContain('{ "member": "app", "unresolved": true, "incomplete": true }')
  })

  it('reads back two producers sharing a workspace', async () => {
    for (const [at, doc] of (await generatedDocuments(5)).entries()) {
      await expectRoundTrip(await twoProducers(doc, at + 1))
    }
  })

  it('takes any layout and member order', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 3)
    const micrograph = await asMicrograph(overlays)
    const parsed: unknown = JSON.parse(await asMacrograph(overlays))
    for (const text of [JSON.stringify(parsed), JSON.stringify(reordered(parsed), null, 3)]) {
      const back = await imported(text)
      expect(await asMicrograph(back)).toBe(micrograph)
    }
  })

  it('takes producers, packages and a workspace\'s dependencies in any order', async () => {
    const reversedLists = new Set<string>()
    const docs = await generatedDocuments(10)
    for (const [at, doc] of docs.entries()) {
      for (const overlays of [await withValues(doc, at + 1), await twoProducers(doc, at + 1)]) {
        const micrograph = await asMicrograph(overlays)
        const macrograph = await asMacrograph(overlays)
        const parsed: unknown = JSON.parse(macrograph)
        if (!isObject(parsed)) {
          throw new Error('A macrograph is an object')
        }
        const producers = objectsOf(parsed['producers'])
        const workspaces = producers.flatMap(producer => objectsOf(producer['workspaces']))
        for (const [name, lists] of [
          ['producers', [producers]],
          ['packages', [listOf(parsed['packages'])]],
          ['dependencies', workspaces.map(workspace => listOf(workspace['dependencies']))],
        ] as const) {
          if (lists.some(list => list.length > 1)) {
            reversedLists.add(name)
          }
        }
        const read = await imported(JSON.stringify(reversed(structuredClone(parsed))))
        expect(await asMicrograph(read)).toBe(micrograph)
        expect(await asMacrograph(read)).toBe(macrograph)
      }
    }
    expect([...reversedLists].sort()).toEqual(['dependencies', 'packages', 'producers'])
  })

  it('takes one producer\'s dependencies in another order than another\'s', async () => {
    for (const [at, doc] of (await generatedDocuments(5)).entries()) {
      const overlays = await twoProducers(doc, at + 1)
      const micrograph = await asMicrograph(overlays)
      const macrograph = await asMacrograph(overlays)
      const parsed: unknown = JSON.parse(macrograph)
      if (!isObject(parsed)) {
        throw new Error('A macrograph is an object')
      }
      const [first] = objectsOf(parsed['producers'])
      if (first) {
        reverseDependencies(first)
      }
      const read = await imported(JSON.stringify(parsed))
      expect(await asMicrograph(read)).toBe(micrograph)
      expect(await asMacrograph(read)).toBe(macrograph)
    }
  })

  it('refuses members and overlays it does not know (E8), or drops them', async () => {
    const macrograph = await modules()
    const expected = await asMicrograph(await imported(JSON.stringify(macrograph)))
    const text = withWorkspace(macrograph, workspace => ({
      ...workspace,
      later: [1],
      overlays: { example: { unknown: { a: 1 } }, other: {}, more: 5 },
      members: workspace.members.map(member => ({ ...member, extra: true })),
    }))
    await expect(imported(text)).rejects.toMatchObject({ rule: 'E8' })
    const read = await imported(text, true)
    expect(await asMicrograph(read)).toBe(expected)
    expect(read.dropped).toEqual([
      { part: 'member', block: 'workspace', key: 'later' },
      { part: 'overlay', name: 'example' },
      { part: 'overlay', name: 'other' },
      { part: 'overlay', name: 'more' },
      { part: 'member', block: 'member', key: 'extra' },
    ])
  })

  it('takes entries that differ only in members it drops as one (E8)', async () => {
    const macrograph = await modules()
    const expected = await asMicrograph(await imported(JSON.stringify(macrograph)))
    const text = withWorkspace(macrograph, workspace => {
      const dependencies = workspace.dependencies ?? []
      const last = dependencies.at(-1)
      if (!last) {
        throw new Error('The example has no dependency')
      }
      return { ...workspace, dependencies: [...dependencies, { ...last, later: 1 }] }
    })
    await expect(imported(text)).rejects.toMatchObject({ rule: 'E8' })
    const read = await imported(text, true)
    expect(await asMicrograph(read)).toBe(expected)
    expect(read.dropped).toEqual([{ part: 'member', block: 'dependency', key: 'later' }])
  })

  it('drops values on a package object outside a producer (E8)', async () => {
    const macrograph = await modules()
    const overlays = { test: { package: [{}] } }
    const listed = (pkg: object) => declared(
      { ...macrograph, packages: [{ package: pkg, overlays }] },
      overlays,
    )
    const expected = await asMicrograph(await imported(listed({ id: 'beta@2.0.0' }), true))
    const text = listed({ id: 'beta@2.0.0', overlays: { test: { producerPackage: {} } } })
    await expect(imported(text)).rejects.toMatchObject({ rule: 'E8' })
    const read = await imported(text, true)
    expect(await asMicrograph(read)).toBe(expected)
    expect(read.dropped).toContainEqual({ part: 'member', block: 'package', key: 'overlays' })
  })

  it('refuses a broken macrograph by the rule it breaks', async () => {
    const macrograph = await modules()
    const refused: [string, ErrorClass, string][] = [
      [JSON.stringify({ ...macrograph, spec: 'other' }), MicroSBOMRecordError, 'W0'],
      [JSON.stringify({ ...macrograph, version: 2 }), MicroSBOMRecordError, 'E5'],
      [withWorkspace(macrograph, workspace => ({ ...workspace, root: 'none' })), MicroSBOMRecordError, 'W3'],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          members: [...workspace.members, workspace.members[0]],
        })),
        MicroSBOMRecordError, 'W3c',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          dependencies: [...(workspace.dependencies ?? []), { member: 'none' }],
          unreached: [3],
        })),
        MicroSBOMRecordError, 'W3b',
      ],
      [
        withWorkspace(macrograph, workspace => ({ ...workspace, unreached: [3] })),
        MicroSBOMRecordError, 'W1',
      ],
      [withWorkspace(macrograph, workspace => ({ ...workspace, unreached: [] })), MicroSBOMRecordError, 'W5'],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          dependencies: [{ member: 'lib', package: { id: 'x' } }],
        })),
        MicroSBOMRecordError, 'W2',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          dependencies: [{ package: { id: 'x' }, incomplete: true }],
        })),
        MicroSBOMRecordError, 'W2',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          dependencies: [{ member: 'lib', incomplete: true }],
        })),
        MicroSBOMRecordError, 'W2',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          members: workspace.members.map(member => ({
            ...member,
            dependencyGroups: [{ name: 'main', unresolved: false }],
          })),
        })),
        MicroSBOMRecordError, 'W2',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          members: workspace.members.map(member => ({
            ...member,
            dependencyGroups: [
              ...(member.dependencyGroups ?? []),
              { name: 'main', direct: [1] },
            ],
          })),
        })),
        MicroSBOMRecordError, 'W3d',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          overlays: { test: { member: [{ a: 1 }] } },
        })),
        GraphOverlayError, 'O1',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          overlays: { environment: 'text' },
        })),
        GraphOverlayError, 'O3',
      ],
      [
        declared({
          ...macrograph,
          packages: [{ package: { id: 'none' }, overlays: { test: { package: [{}] } } }],
        }),
        MicroSBOMMacrographError, 'unknownPackage',
      ],
      [JSON.stringify({ ...macrograph, encoding: 'other' }), MicroSBOMMacrographError, 'encoding'],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          members: workspace.members.map(member => ({
            ...member,
            dependencies: [{ dependency: 9, overlays: { example: { unknown: 1 } } }],
          })),
        })),
        MicroSBOMRecordError, 'W1',
      ],
      [
        JSON.stringify({
          ...macrograph,
          packages: [{ package: { id: 'none' }, overlays: {} }],
        }),
        MicroSBOMMacrographError, 'grammar',
      ],
      [
        JSON.stringify({ ...macrograph, packages: [{ package: { id: 'beta@2.0.0' } }] }),
        MicroSBOMMacrographError, 'grammar',
      ],
      [withWorkspace(macrograph, workspace => ({ ...workspace, overlays: {} })), MicroSBOMMacrographError, 'grammar'],
      [
        withWorkspace(macrograph, workspace => ({ ...workspace, overlays: { cyclonedx: {} } })),
        MicroSBOMMacrographError, 'grammar',
      ],
      [
        withWorkspace(macrograph, workspace => ({ ...workspace, overlays: { cyclonedx: 5 } })),
        MicroSBOMMacrographError, 'grammar',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          dependencies: (workspace.dependencies ?? []).map(entry =>
            'package' in entry
              ? { ...entry, package: { ...entry.package, overlays: { test: { package: [{}] } } } }
              : entry,
          ),
        })),
        GraphOverlayError, 'O1',
      ],
    ]
    for (const [text, kind, rule] of refused) {
      const error = await refusal(text)
      expect(error, text).toBeInstanceOf(kind)
      expect(error, text).toHaveProperty('rule', rule)
    }
  })

  it('refuses a macrograph that is not the one its graph writes', async () => {
    const macrograph = await modules()
    const refused = [
      withWorkspace(macrograph, workspace => ({
        ...workspace,
        dependencies: [...(workspace.dependencies ?? []), { package: { id: 'beta@2.0.0' } }],
      })),
      withWorkspace(macrograph, workspace => ({
        ...workspace,
        dependencies: [...(workspace.dependencies ?? []), { package: { id: 'gamma@1' } }],
      })),
      withWorkspace(macrograph, workspace => ({
        ...workspace,
        overlays: { test: { workspace: {} } },
        members: workspace.members.map(member => ({
          ...member,
          overlays: { test: { member: [{ b: 1 }, { a: 1 }] } },
        })),
      })),
    ]
    for (const text of refused) {
      const error = await refusal(text)
      expect(error).toBeInstanceOf(MicroSBOMMacrographError)
      expect(error).toHaveProperty('rule', 'notCanonical')
    }
  })

  it('refuses producer package values off the first object of their package', async () => {
    let moved = 0
    for (const [at, doc] of (await generatedDocuments(10)).entries()) {
      const parsed: unknown = JSON.parse(await asMacrograph(await withValues(doc, at + 1)))
      if (!isObject(parsed) || !movesToSecond(parsed)) {
        continue
      }
      const error = await refusal(JSON.stringify(parsed))
      expect(error).toBeInstanceOf(MicroSBOMMacrographError)
      expect(error).toHaveProperty('rule', 'notCanonical')
      moved++
    }
    expect(moved).toBeGreaterThan(0)
  })

  it('charges the walks of a macrograph it refuses', async () => {
    const meter = new GraphTreeMeter()
    for (const [at, doc] of (await generatedDocuments(10)).entries()) {
      const parsed: unknown = JSON.parse(await asMacrograph(await withValues(doc, at + 1)))
      if (isObject(parsed) && movesToSecond(parsed)) {
        await expect(
          importMicroSBOM(JSON.stringify(parsed), identity, GENERATED_REGISTRY, { meter }),
        ).rejects.toHaveProperty('rule', 'notCanonical')
        break
      }
    }
    expect(meter.used).toBeGreaterThan(0)
  })

  it('refuses an overlay or claim a macrograph names twice', async () => {
    const [doc = []] = await generatedDocuments(1)
    const macrograph = await asMacrograph(await withValues(doc, 4))
    for (const twice of [
      '"test.workspace":{"id":"n0"},"test.workspace":{"id":"n1"},',
      '"test.workspace":{"id":"n0"},"test.\\u0077orkspace":{"id":"n1"},',
    ].map(members => macrograph.replace(/"overlays": ?\{/, `"overlays":{${members}`)).concat(
      macrograph.replace(
        /"overlays": ?\{/,
        '"claims":{"test.workspace":[{"id":"n0"}],"test.workspace":[{"id":"n1"}]},"overlays":{',
      ),
    )) {
      expect(twice).not.toBe(macrograph)
      const error = await refusal(twice)
      expect(error).toBeInstanceOf(GraphTextError)
      expect(error).toHaveProperty('message', expect.stringContaining('duplicate member'))
    }
  })

  it('refuses macrograph text that is not UTF-8 or no JSON as text', async () => {
    const registries = nativeOverlayRegistries(MICRO_SBOM_SPEC, GENERATED_REGISTRY, MICRO_SBOM_BUILT_INS)
    for (const text of [
      new Uint8Array([...new TextEncoder().encode('{"encoding":"macrograph","a":"'), 0xff, 0x22, 0x7d]),
      new TextEncoder().encode('{"encoding":"macrograph",'),
    ]) {
      const reader = engine().textReader(MICRO_SBOM_SPEC.native, ...registries, false, null, false)
      const read = reader.read()
      await reader.push(text)
      reader.end()
      await expect(read).rejects.toThrow(/^text:\n/)
    }
  })

  it('charges its walks to the budget it is given', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 4)
    for (const text of [await asMicrograph(overlays), await asMacrograph(overlays)]) {
      await expect(
        importMicroSBOM(text, identity, GENERATED_REGISTRY, { treeBudget: 1 }),
      ).rejects.toThrow(MicroSBOMBudgetError)
    }
  })

  it('refuses a micrograph or macrograph that is not I-JSON, where it would skip the member too', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 2)
    const micrograph = await asMicrograph(overlays)
    const macrograph = await asMacrograph(overlays)
    for (const text of [
      `${micrograph.trimEnd().slice(0, -1)},"example.unknown":[{"x":"\\ud800"}]}`,
      `{"x":"\\ud800",${macrograph.trimStart().slice(1)}`,
    ]) {
      const error = await refusal(text)
      expect(error).toBeInstanceOf(GraphTextError)
      expect(error).toHaveProperty('message', 'Document text: has a lone surrogate')
    }
  })

  it('refuses a macrograph that repeats a member name or holds a lone surrogate', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 2)
    const rest = (await asMacrograph(overlays)).trimStart().slice(1)
    for (const [text, message] of [
      [`{"x":1,"x":2,${rest}`, 'duplicate member "x"'],
      [`{"x":1,"\\u0078":2,${rest}`, 'duplicate member "x"'],
      [`{"x":"a\ud800",${rest}`, 'has a lone surrogate'],
    ] as const) {
      const error = await refusal(text)
      expect(error).toBeInstanceOf(GraphTextError)
      expect(error).toHaveProperty('message', `Document text: ${message}`)
    }
  })

  it('refuses a micrograph that repeats a member name', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 2)
    const rest = (await asMicrograph(overlays)).trimStart().slice(1)
    for (const text of [`{"x":1,"x":2,${rest}`, `{"x":1,"\\u0078":2,${rest}`]) {
      const error = await refusal(text)
      expect(error).toBeInstanceOf(GraphTextError)
      expect(error).toHaveProperty('message', expect.stringContaining('duplicate member "x"'))
    }
  })

  it('refuses text that is no JSON as text', async () => {
    const error = await refusal('{"spec":')
    expect(error).toBeInstanceOf(GraphTextError)
    expect(error).toHaveProperty('message', expect.stringMatching(/^Document text: is no JSON: /))
  })

  it('refuses a macrograph that repeats a member name as text', async () => {
    const [doc = []] = await generatedDocuments(1)
    const macrograph = await asMacrograph(await withValues(doc, 2))
    const error = await refusal(`{"encoding":"macrograph",${macrograph.trimStart().slice(1)}`)
    expect(error).toBeInstanceOf(GraphTextError)
    expect(error).toHaveProperty('message', expect.stringMatching(/^Document text: .*encoding/))
  })

  it('refuses JSON other than an object as neither encoding', async () => {
    for (const text of ['[]', '"macrograph"', 'null', '[{"encoding":"macrograph"}]']) {
      const error = await refusal(text)
      expect(error).toBeInstanceOf(MicroSBOMMacrographError)
      expect(error).toHaveProperty('rule', 'encoding')
    }
  })

  it('reads text given in pieces as it reads it whole', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 2)
    const micrograph = await asMicrograph(overlays)
    const macrograph = await asMacrograph(overlays)
    for (const text of [micrograph, macrograph, `{"x":1,"x":2,${macrograph.trimStart().slice(1)}`]) {
      const bytes = new TextEncoder().encode(text)
      const whole = await outcomeOf(text)
      for (const size of [1, 7, 4096]) {
        expect(await outcomeOf(piecesOf(bytes, size))).toBe(whole)
      }
    }
  })

  it('ends a text whose pieces fail with their failure', async () => {
    async function* failing(): AsyncGenerator<Uint8Array> {
      yield new TextEncoder().encode('{"encoding":"macrograph",')
      throw new Error('The pieces failed')
    }
    await expect(importMicroSBOM(failing(), identity, GENERATED_REGISTRY)).rejects.toThrow(
      'The pieces failed',
    )
  })

  it('reads the registry it is given', async () => {
    const [doc = []] = await generatedDocuments(1)
    const macrograph = await asMacrograph(await withValues(doc, 2))
    const plain = await importMicroSBOM(macrograph, identity, MICRO_SBOM_OVERLAYS)
    expect(plain.names).toEqual([])
  })
})
