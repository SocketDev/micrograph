import { describe, expect, it } from 'vitest'

import { isObject } from './document.js'
import { richSBOMMacrograph } from './macrograph.js'
import { RichSBOMMacrographError, importRichSBOM } from './rich-sbom-import.js'
import { GraphTextError } from '../graph/graph-validate.js'
import { RichSBOMOverlays } from '../overlay/overlay.js'
import { GraphOverlayError } from '../overlay/overlay-forms.js'
import { RICH_SBOM_OVERLAYS } from '../overlay/overlay-registry.js'
import { RichSBOMBudgetError } from '../overlay/subject-index.js'
import { RichSBOMRecordError } from '../store/store.js'
import { build as workspaceModules } from '../../examples/workspace-modules/build.js'
import {
  GENERATED_REGISTRY,
  exportedText,
  generatedDocuments,
  twoProducers,
  withValues,
} from '../testing/test-generated-values.js'
import { identity } from '../testing/test-utils.js'

import type {
  RichSBOMMacrograph,
  RichSBOMMacrographWorkspace,
} from './macrograph.js'
import type { GeneratedValues } from '../testing/test-generated-values.js'

type Overlays = RichSBOMOverlays<string, GeneratedValues>

function imported(text: string): Promise<Overlays> {
  return importRichSBOM(text, identity, GENERATED_REGISTRY)
}

type ErrorClass =
  | typeof RichSBOMRecordError
  | typeof GraphOverlayError
  | typeof RichSBOMMacrographError

async function refusal(text: string): Promise<unknown> {
  try {
    await imported(text)
  } catch (error) {
    return error
  }
  throw new Error('The macrograph was read')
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

async function modules(): Promise<RichSBOMMacrograph> {
  const built = await workspaceModules()
  return richSBOMMacrograph(
    await RichSBOMOverlays.load(await built.document(), identity, GENERATED_REGISTRY),
  )
}

function withWorkspace(
  macrograph: RichSBOMMacrograph,
  change: (workspace: RichSBOMMacrographWorkspace) => unknown,
): string {
  const [producer] = macrograph.producers
  const [workspace] = producer?.workspaces ?? []
  if (!producer || !workspace) {
    throw new Error('The example has no workspace')
  }
  return JSON.stringify({
    ...macrograph,
    producers: [{ ...producer, workspaces: [change(workspace)] }],
  })
}

describe('importRichSBOM', () => {
  it('reads a micrograph as RichSBOMOverlays.load does', async () => {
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
    expect(micrographs).toMatch(/"dependsOn":\[[\d,]+\],"package":\d+,"type":"dependency","unresolved":true/)
    expect(micrographs).toMatch(/"type":"dependencyGroup","unresolved":true/)
    const written: string[] = []
    for (const [at, doc] of docs.entries()) {
      written.push(await expectRoundTrip(await withValues(doc, at + 1)))
    }
    // Bodies, and chunk trees of values and of a record's own lists.
    for (const name of [
      'test.note',
      'test.lists/value/notes/chunk',
      'test.lists/value/lines/chunks',
      'test.use/entries/chunk',
    ]) {
      expect(written.join('')).toContain(`"name":"${name}"`)
    }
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

  it('skips members and overlays it does not know (E3)', async () => {
    const macrograph = await modules()
    const expected = await asMicrograph(await imported(JSON.stringify(macrograph)))
    const text = withWorkspace(macrograph, workspace => ({
      ...workspace,
      later: [1],
      overlays: { 'example.unknown': { a: 1 } },
      members: workspace.members.map(member => ({ ...member, extra: true })),
    }))
    expect(await asMicrograph(await imported(text))).toBe(expected)
  })

  it('refuses a broken macrograph by the rule it breaks', async () => {
    const macrograph = await modules()
    const refused: [string, ErrorClass, string][] = [
      [JSON.stringify({ ...macrograph, spec: 'other' }), RichSBOMRecordError, 'W0'],
      [JSON.stringify({ ...macrograph, version: 2 }), RichSBOMRecordError, 'E5'],
      [withWorkspace(macrograph, workspace => ({ ...workspace, root: 'none' })), RichSBOMRecordError, 'W3'],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          members: [...workspace.members, workspace.members[0]],
        })),
        RichSBOMRecordError, 'W3c',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          dependencies: [...(workspace.dependencies ?? []), { member: 'none' }],
          unreached: [3],
        })),
        RichSBOMRecordError, 'W3b',
      ],
      [
        withWorkspace(macrograph, workspace => ({ ...workspace, unreached: [3] })),
        RichSBOMRecordError, 'W1',
      ],
      [withWorkspace(macrograph, workspace => ({ ...workspace, unreached: [] })), RichSBOMRecordError, 'W5'],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          dependencies: [{ member: 'lib', package: { id: 'x' } }],
        })),
        RichSBOMRecordError, 'W2',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          dependencies: [{ package: { id: 'x' }, incomplete: true }],
        })),
        RichSBOMRecordError, 'W2',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          dependencies: [{ member: 'lib', unresolved: true }],
        })),
        RichSBOMRecordError, 'W2',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          members: workspace.members.map(member => ({
            ...member,
            dependencyGroups: [{ name: 'main', unresolved: false }],
          })),
        })),
        RichSBOMRecordError, 'W2',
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
        RichSBOMRecordError, 'W3d',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          overlays: { 'test.member': [{ a: 1 }] },
        })),
        GraphOverlayError, 'O1',
      ],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          overlays: { 'test.workspace': 'text' },
        })),
        GraphOverlayError, 'O3',
      ],
      [
        JSON.stringify({
          ...macrograph,
          packages: [{ package: { id: 'none' }, overlays: { 'test.package': [{}] } }],
        }),
        RichSBOMMacrographError, 'unknownPackage',
      ],
      [JSON.stringify({ ...macrograph, encoding: 'other' }), RichSBOMMacrographError, 'encoding'],
      [
        withWorkspace(macrograph, workspace => ({
          ...workspace,
          members: workspace.members.map(member => ({
            ...member,
            dependencies: [{ dependency: 9, overlays: { 'example.unknown': 1 } }],
          })),
        })),
        RichSBOMRecordError, 'W1',
      ],
      [
        JSON.stringify({
          ...macrograph,
          packages: [{ package: { id: 'none' }, overlays: {} }],
        }),
        RichSBOMMacrographError, 'grammar',
      ],
      [
        JSON.stringify({ ...macrograph, packages: [{ package: { id: 'beta@2.0.0' } }] }),
        RichSBOMMacrographError, 'grammar',
      ],
      [withWorkspace(macrograph, workspace => ({ ...workspace, overlays: {} })), RichSBOMMacrographError, 'grammar'],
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
        members: [
          { key: 'app', dependencyGroups: [{ name: 'main', direct: [0, 2] }] },
          {
            key: 'lib',
            package: { id: 'lib@0.1.0' },
            dependencyGroups: [{ name: 'main', direct: [1] }],
          },
        ],
        dependencies: [
          { member: 'lib' },
          { package: { id: 'alpha@1.0.0' } },
          { package: { id: 'beta@2.0.0' } },
        ],
      })),
      withWorkspace(macrograph, workspace => ({
        ...workspace,
        overlays: { 'test.workspace': {} },
        members: workspace.members.map(member => ({
          ...member,
          overlays: { 'test.member': [{ b: 1 }, { a: 1 }] },
        })),
      })),
    ]
    for (const text of refused) {
      const error = await refusal(text)
      expect(error).toBeInstanceOf(RichSBOMMacrographError)
      expect(error).toHaveProperty('rule', 'notCanonical')
    }
  })

  it('charges its walks to the budget it is given', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 4)
    for (const text of [await asMicrograph(overlays), await asMacrograph(overlays)]) {
      await expect(
        importRichSBOM(text, identity, GENERATED_REGISTRY, { treeBudget: 1 }),
      ).rejects.toThrow(RichSBOMBudgetError)
    }
  })

  it('refuses a micrograph or macrograph that is not I-JSON, where it would skip the member too', async () => {
    const [doc = []] = await generatedDocuments(1)
    const overlays = await withValues(doc, 2)
    const micrograph = await asMicrograph(overlays)
    const macrograph = await asMacrograph(overlays)
    for (const text of [
      `${micrograph.trimEnd().slice(0, -1)},{"type":"example.unknown","x":"\\ud800"}]`,
      `{"x":"\\ud800",${macrograph.trimStart().slice(1)}`,
    ]) {
      const error = await refusal(text)
      expect(error).toBeInstanceOf(GraphTextError)
      expect(error).toHaveProperty('message', 'Document text: has a lone surrogate')
    }
  })

  it('reads the registry it is given', async () => {
    const [doc = []] = await generatedDocuments(1)
    const macrograph = await asMacrograph(await withValues(doc, 2))
    const plain = await importRichSBOM(macrograph, identity, RICH_SBOM_OVERLAYS)
    expect(plain.names).toEqual([])
  })
})
