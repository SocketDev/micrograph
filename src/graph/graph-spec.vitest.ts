import { describe, expect, it } from 'vitest'

import richJson from '../format/rich-sbom-spec.json' with { type: 'json' }
import { RICH_SBOM_HEADER } from '../format/document.js'
import atlasJson from '../testing/test-atlas-spec.json' with { type: 'json' }
import { graphCoreProblems } from './graph-validate.js'
import {
  GraphSpecError,
  compileGraphSpec,
  compileOverlaySet,
  graphOverlayCheck,
} from './graph-spec.js'

describe('a spec', () => {
  it('names builder inputs by its own member', () => {
    expect(compileGraphSpec(atlasJson).inputTypeMember).toBe('of')
  })

  it('refuses a type member a kind also has', () => {
    for (const name of ['typeMember', 'inputTypeMember']) {
      for (const [member, kind] of [
        ['label', 'route'],
        ['next', 'stop'],
        ['unmapped', 'stop'],
      ]) {
        expect(() => compileGraphSpec({ ...atlasJson, [name]: member })).toThrow(
          new GraphSpecError(`Spec ${name}: is a member of ${kind}`),
        )
      }
    }
  })
})

type RichJson = typeof richJson

function richWith(edit: (json: RichJson) => void): RichJson {
  const json = structuredClone(richJson)
  edit(json)
  return json
}

function unresolvedForm(json: RichJson) {
  const form = json.kinds
    .find(kind => kind.name === 'dependency')
    ?.forms?.find(candidate => candidate.name === 'unresolved')
  if (!form) {
    throw new Error('No unresolved dependency form')
  }
  return form
}

function reachLevel(json: RichJson) {
  const level = json.subjects.producerPackage[1]
  if (!level || !('reach' in level)) {
    throw new Error('No reach level')
  }
  return level.reach
}

function refuses(refusals: [string, unknown, string][]) {
  it.each(refusals)('refuses %s', (_, json, detail) => {
    expect(() => compileGraphSpec(json)).toThrow(
      new GraphSpecError(`Spec ${detail}`),
    )
  })
}

describe('a spec naming what it does not have', () => {
  refuses([
    [
      'a flag',
      richWith(json => {
        unresolvedForm(json).flags = ['unresolvd']
      }),
      'kind dependency.unresolved.flags: names no flag unresolvd',
    ],
    [
      'an absent slot',
      richWith(json => {
        unresolvedForm(json).absent = ['dependsOnn']
      }),
      'kind dependency.unresolved.absent: names no slot dependsOnn',
    ],
    [
      "a form's member",
      {
        ...atlasJson,
        kinds: atlasJson.kinds.map(kind => ({
          ...kind,
          forms: kind.forms?.map(form => ({
            ...form,
            members: {
              ...form.members,
              stop: { name: 'stop', target: 'stop' },
            },
          })),
        })),
      },
      'kind stop.visit.members: names no slot stop',
    ],
    [
      "an edge's form",
      richWith(json => {
        json.cycles.through[1] = {
          kind: 'dependency',
          slot: 'subject',
          form: 'modul',
        }
      }),
      'cycles.through[1].form: names no form modul',
    ],
    [
      'a within',
      richWith(json => {
        json.references.forward[1] = {
          kind: 'dependency',
          slot: 'dependsOn',
          within: 'cylce',
        }
      }),
      'references.forward[1].within: is no cycle',
    ],
    [
      "a reached node's form",
      richWith(json => {
        json.reachedWithin.node.form = 'modul'
      }),
      'reachedWithin.node.form: names no form modul',
    ],
  ])
})

describe('a spec letting records name later ones', () => {
  const dependsOn = { kind: 'dependency', slot: 'dependsOn' }
  const module = { kind: 'dependency', slot: 'subject', form: 'module' }
  const forward = (edges: unknown[]) => ({
    ...richJson,
    references: { rule: 'W10', forward: edges },
  })
  refuses([
    [
      'an edge within a cycle of one form',
      forward([{ ...module, within: 'cycle' }]),
      'references.forward[0].form: limits an edge within a cycle to one form',
    ],
    [
      'an edge listed twice',
      forward([{ ...dependsOn, within: 'cycle' }, dependsOn]),
      'references.forward[1]: overlaps references.forward[0]',
    ],
    [
      "an edge of every form after one of a form's",
      forward([module, { kind: 'dependency', slot: 'subject' }]),
      'references.forward[1]: overlaps references.forward[0]',
    ],
  ])

  it('accepts one edge per form', () => {
    expect(() =>
      compileGraphSpec(
        forward([module, { ...module, form: 'package' }, dependsOn]),
      ),
    ).not.toThrow()
  })
})

describe('a spec whose paths meet the wrong kinds', () => {
  refuses([
    [
      'a union part walking from what its slot lists not',
      richWith(json => {
        json.subjects.memberDependency[3] = {
          union: [{ each: 'dependencyGroups', walk: 'unreached' }],
        }
      }),
      'subjects.memberDependency[3].union[0]: walks from no dependencyGroup',
    ],
    [
      'a union part walking from what its level holds not',
      richWith(json => {
        json.subjects.memberDependency[3] = {
          union: [
            { each: 'dependencyGroups', walk: 'group' },
            { level: 1, walk: 'group' },
          ],
        }
      }),
      'subjects.memberDependency[3].union[1]: walks from no workspace',
    ],
    [
      'reach roots ending at two kinds',
      richWith(json => {
        reachLevel(json).roots.push(['workspaces', 'members'])
      }),
      'subjects.producerPackage[1].roots: end at more than one kind',
    ],
    [
      'collecting no package',
      richWith(json => {
        reachLevel(json).collect[0] = ['workspaces', 'members']
      }),
      'subjects.producerPackage[1].collect: end at no package',
    ],
    [
      'collecting no package from what it reaches',
      richWith(json => {
        reachLevel(json).collect[1] = ['reached', 'dependsOn']
      }),
      'subjects.producerPackage[1].collect: leads to no package',
    ],
    [
      'numbering roots ending at no dependency',
      richWith(json => {
        json.numbering.roots = [['workspaces', 'members']]
      }),
      'numbering.roots: end at no dependency',
    ],
    [
      'numbering with no roots',
      richWith(json => {
        json.numbering.roots = []
      }),
      'numbering.roots: is empty',
    ],
    [
      'reached roots ending at no dependency',
      richWith(json => {
        json.reachedWithin.roots = [['members', 'package']]
      }),
      'reachedWithin.roots: end at no dependency',
    ],
    [
      'a reached node naming no member',
      richWith(json => {
        json.reachedWithin.target = 'dependsOn'
      }),
      'reachedWithin.target: leads to no member',
    ],
    [
      'a crossing through no member',
      richWith(json => {
        json.walks.group.cross.via = 'dependsOn'
      }),
      'walks.group.cross.via: leads to no member',
    ],
    [
      'a subject stepping to two kinds',
      richWith(json => {
        json.subjects.use[5] = { slot: 'subject' }
      }),
      'subjects.use[5]: steps through subject of dependency to more than one kind',
    ],
    [
      'a walk stepping to another kind',
      richWith(json => {
        json.walks.unreached.step = 'subject'
      }),
      'walks.unreached.step: steps through subject of dependency to more than one kind',
    ],
  ])
})

describe('distinctByUnlessAlike', () => {
  const labelled = compileGraphSpec({
    ...richJson,
    kinds: richJson.kinds.map(kind =>
      kind.name === 'dependencyGroup'
        ? {
            ...kind,
            identity: [
              ...kind.identity,
              { name: 'label', type: 'string', optional: true },
            ],
          }
        : kind,
    ),
  })
  const doc = (label: string | undefined) => [
    RICH_SBOM_HEADER,
    { type: 'package', id: 'a' },
    { type: 'dependency', package: 1 },
    { type: 'dependencyGroup', name: 'main', direct: [2] },
    {
      type: 'dependencyGroup',
      name: 'main',
      direct: [2],
      ...(label === undefined ? {} : { label }),
    },
    { type: 'member', key: 'app', dependencyGroups: [3, 4] },
    { type: 'workspace', root: 5, members: [5] },
    { type: 'producer', tool: 'example', workspaces: [6] },
  ]
  const rules = async (label: string | undefined) =>
    (await graphCoreProblems(labelled, doc(label))).problems.map(
      ({ rule, at }) => `${rule}@${at}`,
    )

  it('names apart targets that differ in any identity field', async () => {
    expect(await rules('x')).toEqual(['W3d@5'])
  })

  it('leaves alike targets to W8', async () => {
    expect(await rules(undefined)).toEqual(['W8@4'])
  })
})

describe('an overlay set', () => {
  const set = compileOverlaySet(
    {
      overlays: [
        { name: 'flag', value: { type: 'boolean' } },
        { name: 'names', value: { type: 'list', items: { type: 'string' } } },
        { name: 'raw', value: { type: 'json' } },
      ].map(overlay => ({
        ...overlay,
        subject: 'package',
        repeatable: false,
        merge: 'agree',
        written: true,
      })),
    },
    ['package'],
  )

  it('checks booleans, lists of a type, and any JSON value', () => {
    const flag = graphOverlayCheck(set, 'flag')
    expect([true, false].map(flag)).toEqual([true, true])
    expect([0, 'true', null].map(flag)).toEqual([false, false, false])
    const names = graphOverlayCheck(set, 'names')
    expect([[], ['a', 'b']].map(names)).toEqual([true, true])
    const holed: string[] = []
    holed[1] = 'a'
    expect([['a', 1], 'a', { 0: 'a' }, holed].map(names)).toEqual([false, false, false, false])
    const raw = graphOverlayCheck(set, 'raw')
    expect([null, 1, 'a', [{ b: [false] }]].map(raw)).toEqual([true, true, true, true])
    expect([undefined, Number.NaN, new Map()].map(raw)).toEqual([false, false, false])
  })

  it('refuses a required member it has no property for', () => {
    expect(() =>
      compileOverlaySet(
        {
          overlays: [
            {
              name: 'x',
              subject: 'package',
              value: {
                type: 'object',
                properties: { name: { type: 'string' } },
                required: ['nam'],
              },
            },
          ],
        },
        ['package'],
      ),
    ).toThrow(
      new GraphSpecError('Spec overlay x.value.required: names no property nam'),
    )
  })

  it('refuses a list with no item type', () => {
    expect(() =>
      compileOverlaySet(
        {
          overlays: [
            {
              name: 'names',
              subject: 'package',
              repeatable: false,
              merge: 'agree',
              written: true,
              value: { type: 'list' },
            },
          ],
        },
        ['package'],
      ),
    ).toThrow(GraphSpecError)
  })
})
