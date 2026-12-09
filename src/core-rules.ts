import {
  RICH_SBOM_BLOCKS,
  RICH_SBOM_FORMAT,
  isObject,
  isRichSBOMKind,
  isRichSBOMOverlayBody,
} from './document.js'

import type { RichSBOMKind, RichSBOMSlot } from './document.js'

// Rules the builder and the validator both enforce, written once.

export type RichSBOMBreak = {
  rule: 'E5' | 'W0' | 'W3' | 'W3c' | 'W4' | 'W10' | 'W11' | 'W12' | 'W14'
  detail: string
}

export type RichSBOMTargets = Int32Array | readonly number[]

export type RichSBOMNodeAccess = {
  kindOf(node: number): RichSBOMKind
  slotsOf(node: number): readonly RichSBOMSlot[]
  targetsOf(node: number, slot: number): RichSBOMTargets
  // Equal exactly when the members' keys are.
  keyOf(member: number): unknown
}

type NodeRule = (
  nodes: RichSBOMNodeAccess,
  node: number,
) => RichSBOMBreak | undefined

const w14: NodeRule = (nodes, producer) =>
  nodes.targetsOf(producer, 0).length
    ? undefined
    : { rule: 'W14', detail: 'the producer has no workspace' }

const w3: NodeRule = (nodes, workspace) => {
  const [root] = nodes.targetsOf(workspace, 0)
  return root !== undefined && nodes.targetsOf(workspace, 1).includes(root)
    ? undefined
    : { rule: 'W3', detail: 'the workspace root is none of its members' }
}

const w3c: NodeRule = (nodes, workspace) => {
  const members = nodes.targetsOf(workspace, 1)
  const keys = new Set<unknown>()
  for (const member of members) {
    keys.add(nodes.keyOf(member))
  }
  return keys.size === members.length
    ? undefined
    : { rule: 'W3c', detail: 'two members of the workspace have one key' }
}

export const breaksW4: NodeRule = (nodes, node) => {
  for (const [slot, { name, arity }] of nodes.slotsOf(node).entries()) {
    const targets = nodes.targetsOf(node, slot)
    if (arity === 'set') {
      for (let at = 1; at < targets.length; at++) {
        if ((targets[at - 1] ?? 0) >= (targets[at] ?? 0)) {
          return {
            rule: 'W4',
            detail: `${name} is not ascending without repeats`,
          }
        }
      }
    } else if (targets.length > 1 && new Set(targets).size < targets.length) {
      return { rule: 'W4', detail: `${name} repeats an entry` }
    }
  }
  return undefined
}

const replacementW12: NodeRule = (nodes, replacement) => {
  const [from] = nodes.targetsOf(replacement, 0)
  const [to] = nodes.targetsOf(replacement, 1)
  // Nodes of two kinds are two nodes, so a subject alone tells its form.
  const subject = (dependency: number | undefined) =>
    dependency === undefined ? undefined : nodes.targetsOf(dependency, 0)[0]
  return from !== undefined && from !== to && subject(from) === subject(to)
    ? undefined
    : {
        rule: 'W12',
        detail: 'from and to are not two dependencies of one package or member',
      }
}

const groupW12: NodeRule = (nodes, group) => {
  const replacements = nodes.targetsOf(group, 1)
  const froms = new Set<number | undefined>()
  const tos: (number | undefined)[] = []
  for (const replacement of replacements) {
    froms.add(nodes.targetsOf(replacement, 0)[0])
    tos.push(nodes.targetsOf(replacement, 1)[0])
  }
  return froms.size === replacements.length && !tos.some(to => froms.has(to))
    ? undefined
    : {
        rule: 'W12',
        detail: 'two replacements of the group share a from, or a to is a from',
      }
}

export const RICH_SBOM_NODE_RULES: {
  readonly [Kind in RichSBOMKind]: readonly NodeRule[]
} = {
  producer: [w14],
  workspace: [w3, w3c],
  member: [],
  dependencyGroup: [groupW12],
  dependency: [],
  replacement: [replacementW12],
  package: [],
}

export function richSBOMNodeBreak(
  nodes: RichSBOMNodeAccess,
  node: number,
): RichSBOMBreak | undefined {
  for (const rule of RICH_SBOM_NODE_RULES[nodes.kindOf(node)]) {
    const broken = rule(nodes, node)
    if (broken) {
      return broken
    }
  }
  return undefined
}

export function breaksW10(
  nodes: RichSBOMNodeAccess,
  node: number,
  inOneCycle: (from: number, to: number) => boolean,
): RichSBOMBreak | undefined {
  for (const [slot, { name }] of nodes.slotsOf(node).entries()) {
    if (name === 'member') {
      continue
    }
    for (const to of nodes.targetsOf(node, slot)) {
      if (to >= node && !(name === 'dependsOn' && inOneCycle(node, to))) {
        return { rule: 'W10', detail: `${name} names the later record ${to}` }
      }
    }
  }
  return undefined
}

export function richSBOMHeaderBreak(
  doc: readonly unknown[],
): RichSBOMBreak | undefined {
  const [header] = doc
  if (!isObject(header) || header['type'] !== 'header') {
    return { rule: 'W0', detail: 'the first record is no header' }
  }
  return header['format'] === RICH_SBOM_FORMAT
    ? undefined
    : { rule: 'E5', detail: `no reader for ${String(header['format'])}` }
}

export type RichSBOMRecordClass = RichSBOMKind | 'body' | 'scoped' | undefined

export function classifyRichSBOMRecords(doc: readonly unknown[]): {
  classes: RichSBOMRecordClass[]
  outOfBlock: { at: number; detail: string }[]
} {
  const classes: RichSBOMRecordClass[] = []
  const outOfBlock: { at: number; detail: string }[] = []
  let block = 0
  let scoped = false
  for (const [at, record] of doc.entries()) {
    const type = isObject(record) ? record['type'] : undefined
    if (type === 'overlay' && isObject(record)) {
      block = RICH_SBOM_BLOCKS.length
      if (!isRichSBOMOverlayBody(record)) {
        scoped = true
        classes.push('scoped')
        continue
      }
      if (scoped) {
        outOfBlock.push({ at, detail: 'a body after a scoped overlay' })
      }
      classes.push('body')
    } else if (isRichSBOMKind(type)) {
      const order = RICH_SBOM_BLOCKS.indexOf(type)
      if (order < block) {
        outOfBlock.push({ at, detail: `a ${type} out of its block` })
      }
      block = Math.max(block, order)
      classes.push(type)
    } else {
      classes.push(undefined)
    }
  }
  return { classes, outOfBlock }
}
