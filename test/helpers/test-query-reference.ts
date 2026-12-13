import { canonicalJson } from '../../src/util/canonical-json.js'
import { dependenciesOf as dependenciesByPackage } from './test-domain.js'
import { referenceDropped } from './test-dropped-reference.js'
import {
  type ReferencePaths,
  chainedPaths,
  nearTargets,
  placedPaths,
  referenceComponents,
  referenceDominators,
  referenceGraphItems,
  referencePaths,
  referenceWhy,
} from './test-paths-reference.js'
import { type SubjectKind, type SubjectPath, isSubjectKind, referenceSubjects } from './test-subjects-reference.js'
import {
  type ReferenceWalk,
  fieldsAt,
  groupWalk,
  numbers,
  stepEdges,
  stepsReference,
  transposed,
  unreachedWalk,
} from './test-walk-reference.js'

import type { GraphCrossingEntry, GraphKeyCount, GraphQueryArg, GraphQueryNode, GraphValuePredicate } from '../../src/query/graph-query.js'

export type ReferenceOverlay = {
  readonly kind: SubjectKind
  readonly values: readonly (readonly [path: SubjectPath, text: string])[]
}

export type ReferenceHost = {
  readonly overlays?: ReadonlyMap<string, ReferenceOverlay>
  readonly unresolvedOverlays?: readonly string[]
}

export type ReferenceParams = Readonly<Record<string, string | readonly string[]>>

type ReferenceProblem = { readonly kind: 'unresolved' | 'incomplete'; readonly nodes: readonly number[] }

type ReferenceAnswer =
  | { readonly ok: true; readonly value: unknown; readonly problems: readonly ReferenceProblem[] }
  | { readonly ok: false; readonly error: { readonly kind: 'query'; readonly rule: 'param' | 'limit' }; readonly problems: readonly ReferenceProblem[] }

type State = readonly [source: number, node: number]

type Value =
  | { readonly sort: 'nodes'; readonly nodes: readonly number[] }
  | { readonly sort: 'subjects'; readonly kind: SubjectKind; readonly paths: readonly SubjectPath[] }
  | {
      readonly sort: 'paths'
      readonly cross: GraphCrossingEntry | undefined
      readonly sources: readonly number[]
      readonly targets: readonly number[]
      readonly within: ReadonlySet<number> | undefined
    }
  | { readonly sort: 'answer'; readonly value: unknown }

// The most search steps a listing or count reference takes before giving up.
const MOST = 2_000_000

const MAX_SAFE = BigInt(Number.MAX_SAFE_INTEGER)

export function corpusCount(count: number | bigint): number | { readonly $bigint: string } {
  const big = BigInt(count)
  return big <= MAX_SAFE ? Number(big) : { $bigint: String(big) }
}

class Unanswerable extends Error {}

function parsed(text: string): unknown {
  return JSON.parse(text)
}

function keyed(text: string, by: readonly string[]): string[] {
  let at = parsed(text)
  for (const name of by) {
    const member = typeof at === 'object' && at !== null && !Array.isArray(at) ? Object.entries(at).find(([key]) => key === name) : undefined
    if (!member) {
      return []
    }
    at = member[1]
  }
  return [canonicalJson(at)]
}

function sortedUnique(nodes: Iterable<number>): number[] {
  return [...new Set(nodes)].sort((a, b) => a - b)
}

/** Every `*` any run of code points, every `?` one, every other character itself. */
function globMatches(glob: string, text: string): boolean {
  const pattern = [...glob]
  const chars = [...text]
  const memo = new Map<string, boolean>()
  const from = (g: number, t: number): boolean => {
    const key = `${g},${t}`
    const known = memo.get(key)
    if (known !== undefined) {
      return known
    }
    const char = pattern[g]
    const found =
      char === undefined
        ? t === chars.length
        : char === '*'
          ? from(g + 1, t) || (t < chars.length && from(g, t + 1))
          : t < chars.length && (char === '?' || char === chars[t]) && from(g + 1, t + 1)
    memo.set(key, found)
    return found
  }
  return from(0, 0)
}

// Values `eq`, `in` and `equals` compare with are data, whatever they hold.
function isComparedValue(holder: object, name: string): boolean {
  return name === 'equals' || ('pred' in holder && (holder.pred === 'eq' || holder.pred === 'in') && name !== 'pred')
}

function paramNames(value: unknown, found: Set<string>): Set<string> {
  if (Array.isArray(value)) {
    value.forEach(item => paramNames(item, found))
  } else if (typeof value === 'object' && value !== null) {
    if ('arg' in value && value.arg === 'param' && 'name' in value && typeof value.name === 'string') {
      found.add(value.name)
    }
    Object.entries(value).forEach(([name, item]) => isComparedValue(value, name) || paramNames(item, found))
  }
  return found
}

function isJsonObject(value: unknown): value is Readonly<Record<string, unknown>> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** Two-valued: a value of a type a test does not take fails it. */
function predicateHolds(pred: GraphValuePredicate, value: unknown, globs: (arg: GraphQueryArg) => readonly string[]): boolean {
  const holds = (test: GraphValuePredicate, at: unknown) => predicateHolds(test, at, globs)
  switch (pred.pred) {
    case 'eq':
      return canonicalJson(value) === canonicalJson(pred.value)
    case 'in':
      return pred.values.some(each => canonicalJson(value) === canonicalJson(each))
    case 'cmp': {
      if (typeof value !== 'number') {
        return false
      }
      const orders = { '<': value < pred.value, '<=': value <= pred.value, '>': value > pred.value, '>=': value >= pred.value }
      return orders[pred.op]
    }
    case 'glob':
      return typeof value === 'string' && globs(pred.match).some(glob => globMatches(glob, value))
    case 'field':
      return isJsonObject(value) && Object.hasOwn(value, pred.name) && holds(pred.test, value[pred.name])
    case 'any':
      return Array.isArray(value) && value.some(element => holds(pred.test, element))
    case 'and':
      return pred.tests.every(test => holds(test, value))
    case 'or':
      return pred.tests.some(test => holds(test, value))
    case 'not':
      return !holds(pred.test, value)
    case 'exists':
      return true
  }
}

export type ReferenceDomain = { readonly reads?: string; readonly unreached: boolean }

/**
 * The answer query language §4–§7 give `node` over a MicroSBOM document, by brute force; undefined where
 * the search would be too long.
 */
export function referenceAnswer(
  doc: readonly unknown[],
  host: ReferenceHost,
  node: GraphQueryNode,
  params: ReferenceParams = {},
  maxParamValues = Infinity,
  { reads, unreached: unreachedBound }: ReferenceDomain = { unreached: true },
): ReferenceAnswer | undefined {
  const type = (at: number) => fieldsAt(doc, at)['type']
  const of = (kind: string) => doc.flatMap((_, at) => (type(at) === kind ? [at] : []))
  const slotFields = (node: number, slot: string) =>
    type(node) !== 'dependency' ? [slot] : slot === 'subject' ? ['package', 'member'] : slot === 'dependsOn' ? [slot] : []
  const subjectOf = (dependency: number): number | undefined => {
    const fields = fieldsAt(doc, dependency)
    const named = fields['package'] ?? fields['member']
    return typeof named === 'number' ? named : undefined
  }
  const overlays = host.overlays ?? new Map<string, ReferenceOverlay>()
  const marked = new Set<number>()
  const ends = new Set(
    (host.unresolvedOverlays ?? []).flatMap(name => (overlays.get(name)?.values ?? []).map(([path]) => path.at(-1) ?? -1)),
  )
  for (const dependency of of('dependency')) {
    const named = subjectOf(dependency)
    if (ends.has(dependency) || (named !== undefined && ends.has(named))) {
      marked.add(dependency)
    }
  }
  const isUnresolved = (at: number) => fieldsAt(doc, at)['unresolved'] === true || marked.has(at)
  const isIncomplete = (at: number) => fieldsAt(doc, at)['incomplete'] === true
  const problemsOf = (nodes: Iterable<number>): ReferenceProblem[] => {
    const sorted = sortedUnique(nodes)
    return [
      { kind: 'unresolved' as const, nodes: sorted.filter(at => !isIncomplete(at)) },
      { kind: 'incomplete' as const, nodes: sorted.filter(isIncomplete) },
    ].filter(problem => problem.nodes.length > 0)
  }

  const read = paramNames(node, new Set())
  for (const name of read) {
    if (!Object.hasOwn(params, name)) {
      return { ok: false, error: { kind: 'query', rule: 'param' }, problems: [] }
    }
  }
  for (const name of read) {
    const given = params[name]
    if (Array.isArray(given) && given.length > maxParamValues) {
      return { ok: false, error: { kind: 'query', rule: 'limit' }, problems: [] }
    }
  }

  const subjects = referenceSubjects(doc)
  const groups = groupWalk(doc)
  const unreached = unreachedWalk(doc)
  const dependsOn = stepEdges(doc, 'type', 'dependency', 'dependsOn')
  const caveat = new Set<number>()
  const add = (nodes: Iterable<number>) => {
    for (const at of nodes) {
      caveat.add(at)
    }
  }
  const pathsOf = (
    walk: ReferenceWalk,
    sources: readonly number[],
    targets: readonly number[],
    cross: GraphCrossingEntry | undefined,
    within?: ReadonlySet<number>,
  ): ReferencePaths => referencePaths(walk, sources, targets, cross, isUnresolved, within)
  // §7: a list of roots or steps an unresolved node holds may not be all.
  const hides = (node: number, slot: string) =>
    ((type(node) === 'dependencyGroup' && slot === 'direct') || (type(node) === 'dependency' && slot === 'dependsOn')) &&
    isUnresolved(node)
  const slotOf = (node: number, slot: string): number[] => {
    const value = fieldsAt(doc, node)[slot]
    return typeof value === 'number' ? [value] : numbers(value)
  }
  const passedReach = (producers: readonly number[]) => {
    const workspaces = producers.flatMap(producer => slotOf(producer, 'workspaces'))
    const groupsOf = workspaces.flatMap(workspace => slotOf(workspace, 'members')).flatMap(member => slotOf(member, 'dependencyGroups'))
    add(groupsOf.filter(group => hides(group, 'direct')))
    const replacements = groupsOf.flatMap(group => slotOf(group, 'replacements'))
    const reached = new Set([
      ...workspaces.flatMap(workspace => slotOf(workspace, 'unreached')),
      ...groupsOf.flatMap(group => slotOf(group, 'direct')),
      ...replacements.flatMap(replacement => [...slotOf(replacement, 'from'), ...slotOf(replacement, 'to')]),
    ])
    for (const node of reached) {
      for (const next of dependsOn.get(node) ?? []) {
        reached.add(next)
      }
    }
    add([...reached].filter(node => hides(node, 'dependsOn')))
  }
  const PREFIX: Partial<Record<SubjectKind, SubjectKind>> = { use: 'group', memberDependency: 'member' }
  // §7 counts a source that lists no roots too.
  const passedPrefixes = (kind: SubjectKind, keep: (prefix: SubjectPath) => boolean = () => true) => {
    const prefix = PREFIX[kind]
    if (!prefix) {
      return
    }
    const prefixes = subjects.of(prefix).filter(keep)
    const anchors = sortedUnique(prefixes.map(path => path.at(-1) ?? -1))
    if (kind === 'use') {
      add(pathsOf(groups, anchors, [], undefined).caveat(anchors))
    }
    if (kind === 'memberDependency') {
      const sources = sortedUnique(anchors.flatMap(member => numbers(fieldsAt(doc, member)['dependencyGroups'])))
      const workspaces = sortedUnique(prefixes.map(path => path[1] ?? -1))
      add(pathsOf(groups, sources, [], undefined).caveat(sources))
      add(pathsOf(unreached, workspaces, [], undefined).caveat(workspaces))
    }
  }
  const byPackage = dependenciesByPackage(doc)
  const dependenciesOf = (packages: readonly number[]) => new Map(packages.map(pkg => [pkg, byPackage.get(pkg) ?? []]))
  const ordered = (kind: SubjectKind, paths: Iterable<SubjectPath>): SubjectPath[] => {
    const wanted = new Set([...paths].map(path => path.join()))
    return subjects.of(kind).filter(path => wanted.has(path.join()))
  }
  const textValue = (arg: GraphQueryArg): readonly string[] => {
    if (arg.arg === 'literal') {
      return [arg.value]
    }
    const given = params[arg.name] ?? []
    return typeof given === 'string' ? [given] : given
  }

  const nodesOf = (value: Value): readonly number[] => {
    if (value.sort !== 'nodes') {
      throw new Error(`Expected nodes, not ${value.sort}`)
    }
    return value.nodes
  }
  const withinOf = (at: GraphQueryNode | undefined, scope: ReadonlyMap<string, Value>): ReadonlySet<number> | undefined =>
    at === undefined ? undefined : new Set(nodesOf(evaluate(at, scope)))
  const subjectsOf = (value: Value): { kind: SubjectKind; paths: readonly SubjectPath[] } => {
    if (value.sort !== 'subjects') {
      throw new Error(`Expected subjects, not ${value.sort}`)
    }
    return value
  }

  const evaluate = (at: GraphQueryNode, scope: ReadonlyMap<string, Value>): Value => {
    switch (at.op) {
      case 'nodes': {
        const all = of(at.kind)
        if (at.field === undefined || at.match === undefined) {
          return { sort: 'nodes', nodes: all }
        }
        const { field } = at
        const matches = textValue(at.match)
        return {
          sort: 'nodes',
          nodes: all.filter(node => {
            const text = fieldsAt(doc, node)[field]
            return (
              typeof text === 'string' &&
              matches.some(match => (at.exact ? match === text : globMatches(match, text)))
            )
          }),
        }
      }
      case 'follow': {
        const input = nodesOf(evaluate(at.input, scope))
        add(input.filter(node => hides(node, at.slot)))
        return {
          sort: 'nodes',
          nodes: sortedUnique(
            input.flatMap(node => slotFields(node, at.slot).flatMap(field => slotOf(node, field))),
          ),
        }
      }
      case 'listers': {
        const input = new Set(nodesOf(evaluate(at.input, scope)))
        add(of(at.kind).filter(node => hides(node, at.slot)))
        return {
          sort: 'nodes',
          nodes: of(at.kind).filter(node =>
            slotFields(node, at.slot).some(field => slotOf(node, field).some(target => input.has(target))),
          ),
        }
      }
      case 'steps':
      case 'reverseSteps': {
        const seeds = nodesOf(evaluate(at.input, scope))
        const edges = at.op === 'steps' ? dependsOn : transposed(dependsOn)
        if (at.op === 'steps') {
          const depth = Math.min(at.depth ?? Infinity, doc.length)
          let image = new Set(seeds)
          for (let k = 0; k < depth && image.size; k++) {
            add([...image].filter(node => hides(node, 'dependsOn')))
            image = new Set([...image].flatMap(node => edges.get(node) ?? []))
          }
        } else {
          add(of('dependency').filter(isUnresolved))
        }
        return { sort: 'nodes', nodes: stepsReference(edges, seeds, at.depth ?? Infinity, doc.length) }
      }
      case 'ends': {
        const input = subjectsOf(evaluate(at.input, scope))
        return { sort: 'nodes', nodes: sortedUnique(input.paths.map(path => path.at(-1) ?? -1)) }
      }
      case 'sources': {
        const relation = evaluate(at.input, scope)
        if (relation.sort !== 'paths') {
          throw new Error('sources takes paths')
        }
        const paths = pathsOf(groups, relation.sources, relation.targets, relation.cross, relation.within)
        add(paths.caveat(relation.sources))
        return { sort: 'nodes', nodes: relation.sources.filter(source => paths.reaches(source)) }
      }
      case 'set': {
        const left = evaluate(at.left, scope)
        const right = evaluate(at.right, scope)
        const combine = (a: readonly string[], b: readonly string[]) => {
          const inB = new Set(b)
          switch (at.operation) {
            case 'union':
              return [...a, ...b]
            case 'intersect':
              return a.filter(key => inB.has(key))
            case 'except':
              return a.filter(key => !inB.has(key))
          }
        }
        if (left.sort === 'nodes' && right.sort === 'nodes') {
          const keys = combine(left.nodes.map(String), right.nodes.map(String))
          return { sort: 'nodes', nodes: sortedUnique(keys.map(Number)) }
        }
        const a = subjectsOf(left)
        const b = subjectsOf(right)
        if (a.kind !== b.kind) {
          throw new Error(`set combines ${a.kind} and ${b.kind} subjects`)
        }
        const keys = new Set(combine(a.paths.map(path => path.join()), b.paths.map(path => path.join())))
        return { sort: 'subjects', kind: a.kind, paths: subjects.of(a.kind).filter(path => keys.has(path.join())) }
      }
      case 'let': {
        const bound = new Map(scope)
        bound.set(at.name, evaluate(at.value, scope))
        return evaluate(at.body, bound)
      }
      case 'ref': {
        const bound = scope.get(at.name)
        if (!bound) {
          throw new Error(`No ${at.name} is bound`)
        }
        return bound
      }
      case 'subjects': {
        if (!isSubjectKind(at.kind) || at.field !== undefined) {
          throw new Error(`No reference for subjects ${at.kind}`)
        }
        passedPrefixes(at.kind)
        if (at.kind === 'producerPackage') {
          passedReach(of('producer'))
        }
        return { sort: 'subjects', kind: at.kind, paths: subjects.of(at.kind) }
      }
      case 'up':
      case 'under': {
        const input = subjectsOf(evaluate(at.input, scope))
        if (!isSubjectKind(at.kind)) {
          throw new Error(`No subject kind ${at.kind}`)
        }
        if (at.op === 'up') {
          const lift = subjects.lift(input.kind, at.kind)
          if (!lift) {
            throw new Error(`No lift from ${input.kind} to ${at.kind}`)
          }
          return {
            sort: 'subjects',
            kind: at.kind,
            paths: ordered(at.kind, input.paths.flatMap(path => {
                const lifted = lift(path)
                return lifted ? [lifted] : []
              })),
          }
        }
        const lift = subjects.lift(at.kind, input.kind)
        if (!lift) {
          throw new Error(`No lift from ${at.kind} to ${input.kind}`)
        }
        const wanted = new Set(input.paths.map(path => path.join()))
        const prefix = PREFIX[at.kind]
        if (prefix && subjects.chain(at.kind, input.kind)?.[0] === 'end') {
          const toInput = prefix === input.kind ? (path: SubjectPath) => path : subjects.lift(prefix, input.kind)
          passedPrefixes(at.kind, path => wanted.has(toInput?.(path)?.join() ?? ''))
        } else {
          passedPrefixes(at.kind)
        }
        if (at.kind === 'producerPackage') {
          passedReach(sortedUnique(input.paths.map(path => path[0] ?? -1)))
        }
        return {
          sort: 'subjects',
          kind: at.kind,
          paths: subjects.of(at.kind).filter(path => wanted.has(lift(path)?.join() ?? '')),
        }
      }
      case 'at': {
        const input = subjectsOf(evaluate(at.input, scope))
        const wanted = new Set(nodesOf(evaluate(at.nodes, scope)))
        // Each node kind is at one level of a MicroSBOM subject kind at most.
        return { sort: 'subjects', kind: input.kind, paths: input.paths.filter(path => path.some(node => wanted.has(node))) }
      }
      case 'direct': {
        const input = subjectsOf(evaluate(at.input, scope))
        if (input.kind !== 'use') {
          throw new Error(`No walk ends ${input.kind} subjects`)
        }
        add(input.paths.map(path => path.at(-2) ?? -1).filter(group => hides(group, 'direct')))
        return {
          sort: 'subjects',
          kind: input.kind,
          paths: input.paths.filter(path => groups.roots(path.at(-2) ?? -1).includes(path.at(-1) ?? -1)),
        }
      }
      case 'where': {
        if (at.via !== undefined) {
          const { via, ...test } = at
          const inputKind = subjectsOf(evaluate(at.input, scope)).kind
          const matched: GraphQueryNode = { ...test, input: { op: 'subjects', kind: via }, negate: false }
          const lifted: GraphQueryNode = { op: 'under', input: matched, kind: inputKind }
          return evaluate({ op: 'set', operation: at.negate ? 'except' : 'intersect', left: at.input, right: lifted }, scope)
        }
        const input = subjectsOf(evaluate(at.input, scope))
        const overlay = overlays.get(at.overlay)
        if (!overlay || overlay.kind !== input.kind) {
          throw new Error(`No reference for where ${at.overlay}`)
        }
        const { test, equals, match } = at
        const held = (text: string): boolean =>
          test === 'exists' ||
          (test === 'eq' && text === canonicalJson(equals)) ||
          (test === 'match' && match !== undefined && predicateHolds(match, JSON.parse(text), textValue))
        const matching = new Set(overlay.values.flatMap(([path, text]) => (held(text) ? [path.join()] : [])))
        return {
          sort: 'subjects',
          kind: input.kind,
          paths: input.paths.filter(path => matching.has(path.join()) !== at.negate),
        }
      }
      case 'countBy': {
        const input = subjectsOf(evaluate(at.input, scope))
        const kind = at.via ?? input.kind
        const overlay = overlays.get(at.overlay)
        const lift =
          at.via === undefined ? (path: SubjectPath) => path : isSubjectKind(at.via) ? subjects.lift(input.kind, at.via) : undefined
        if (!overlay || overlay.kind !== kind || !lift) {
          throw new Error(`No reference for countBy ${at.overlay}`)
        }
        const via = at.via === undefined ? {} : { via: at.via }
        evaluate({ op: 'where', input: at.input, overlay: at.overlay, test: 'exists', negate: false, ...via }, scope)
        const held = new Map<string, string[]>()
        for (const [path, text] of overlay.values) {
          held.set(path.join(), [...(held.get(path.join()) ?? []), text])
        }
        const byKey = new Map<string, SubjectPath[]>()
        const none: SubjectPath[] = []
        for (const path of input.paths) {
          const keys = new Set((held.get(lift(path)?.join() ?? '') ?? []).flatMap(text => keyed(text, at.by ?? [])))
          if (!keys.size) {
            none.push(path)
          }
          for (const key of keys) {
            byKey.set(key, [...(byKey.get(key) ?? []), path])
          }
        }
        const listed = (paths: SubjectPath[]) => (at.subjects ? { subjects: paths } : {})
        return {
          sort: 'answer',
          value: {
            sort: 'countBy',
            counts: [
              ...[...byKey.keys()]
                .sort()
                .map((key): GraphKeyCount => {
                  const paths = byKey.get(key) ?? []
                  return { key: parsed(key), count: paths.length, ...listed(paths) }
                }),
              ...(none.length ? [{ none: none.length, ...listed(none) }] : []),
            ],
          },
        }
      }
      case 'paths': {
        if (at.walk !== 'group') {
          throw new Error(`No reference for paths over ${at.walk}`)
        }
        return {
          sort: 'paths',
          cross: at.cross,
          sources: nodesOf(evaluate(at.sources, scope)),
          targets: nodesOf(evaluate(at.targets, scope)),
          within: withinOf(at.within, scope),
        }
      }
      case 'dominators': {
        const relation = evaluate(at.input, scope)
        if (relation.sort !== 'paths') {
          throw new Error(`${at.op} takes paths`)
        }
        const { sources, targets, cross } = relation
        const paths = pathsOf(groups, sources, targets, cross)
        add(paths.caveat(sources))
        return { sort: 'answer', value: { sort: 'dominators', listings: referenceDominators(paths, sources, targets, at.bySource) } }
      }
      case 'count':
      case 'shortest':
      case 'all':
      case 'reaches':
      case 'graph':
      case 'components': {
        const relation = evaluate(at.input, scope)
        if (relation.sort !== 'paths') {
          throw new Error(`${at.op} takes paths`)
        }
        const { sources, targets, cross, within } = relation
        const paths = pathsOf(groups, sources, targets, cross, within)
        add(paths.caveat(sources))
        return { sort: 'answer', value: selected(at.op, at.op === 'shortest' ? at.k : Infinity, paths, sources) }
      }
      case 'depth': {
        const relation = evaluate(at.input, scope)
        if (relation.sort !== 'paths') {
          throw new Error('depth takes paths')
        }
        const { sources, targets, cross } = relation
        const paths = pathsOf(groups, sources, targets, cross)
        add(paths.caveat(sources))
        const fewest = (source: number) => {
          const found = paths.listed(source, MOST)
          if (!found) {
            throw new Unanswerable()
          }
          return new Map([...found].map(([target, listed]) => [target, listed.reduce((least, path) => Math.min(least, path.states.length), Infinity)]))
        }
        const depths = at.bySource
          ? sources.flatMap(source => [...fewest(source)].sort(([a], [b]) => a - b).map(([target, depth]) => ({ source, target, depth })))
          : [
              ...sources
                .map(fewest)
                .flatMap(found => [...found])
                .reduce((least, [target, depth]) => least.set(target, Math.min(depth, least.get(target) ?? depth)), new Map<number, number>()),
            ]
              .sort(([a], [b]) => a - b)
              .map(([target, depth]) => ({ target, depth }))
        return { sort: 'answer', value: { sort: 'depth', depths } }
      }
      case 'why': {
        const packages = nodesOf(evaluate(at.packages, scope))
        const sources = at.sources ? nodesOf(evaluate(at.sources, scope)) : of('member')
        const dependencies = dependenciesOf(packages)
        const targets = sortedUnique([...dependencies.values()].flat())
        const paths = pathsOf(groups, sources, targets, at.cross, withinOf(at.within, scope))
        add(paths.caveat(sources))
        const found = referenceWhy(paths, sources, dependencies, MOST)
        if (!found) {
          throw new Unanswerable()
        }
        const { k, total } = at
        const listed = at.bySource ? found.bySource : found.together
        const chained = chainedPaths(listed.map(listing => listing.paths.slice(0, k)))
        return {
          sort: 'answer',
          value: {
            sort: 'why',
            listings: listed.map((listing, index) => ({
              package: listing.package,
              ...(listing.source === undefined ? {} : { source: listing.source }),
              ...chained[index],
              ...(total ? { total: corpusCount(listing.paths.length) } : {}),
            })),
          },
        }
      }
      case 'dropped': {
        const packages = nodesOf(evaluate(at.packages, scope))
        const sources = at.sources ? nodesOf(evaluate(at.sources, scope)) : of('member')
        const removed = new Set([...dependenciesOf(packages).values()].flat())
        const paths = pathsOf(groups, sources, [...removed], at.cross)
        add(paths.caveat(sources))
        const items = (at.bySource ? sources.map(source => [source]) : [sources]).flatMap(read => {
          const found = referenceDropped(paths.reading(read), node => removed.has(node), node => slotOf(node, 'package'), packages)
          if (!found) {
            return []
          }
          const caveat = paths.caveat(read)
          return [
            {
              ...(at.bySource ? { source: read[0] ?? -1 } : {}),
              ...found,
              unresolved: caveat.filter(node => !isIncomplete(node)),
              incomplete: caveat.filter(isIncomplete),
            },
          ]
        })
        return { sort: 'answer', value: { sort: 'dropped', listings: items } }
      }
      case 'introducedBy': {
        const packages = nodesOf(evaluate(at.packages, scope))
        const named = dependenciesOf(packages)
        const usesTo = (targets: readonly number[]): SubjectPath[] => {
          const paths = pathsOf(groups, groups.sources, sortedUnique(targets), at.cross)
          add(paths.caveat(groups.sources))
          const graphs = new Map(groups.sources.map(group => [group, paths.graph(group)?.states ?? []]))
          return subjects.of('use').filter(path => {
            const [group = -1, node = -1] = path.slice(-2)
            return (
              groups.roots(group).includes(node) &&
              (graphs.get(group) ?? []).some(([source, state]) => source === group && state === node)
            )
          })
        }
        const all = usesTo([...named.values()].flat())
        if (at.byPackage === true) {
          const listings = packages.flatMap(pkg => {
            const uses = usesTo(named.get(pkg) ?? [])
            return uses.length === 0 ? [] : [{ package: pkg, uses }]
          })
          return { sort: 'answer', value: { sort: 'introducedBy', listings } }
        }
        return { sort: 'subjects', kind: 'use', paths: all }
      }
      case 'dependents':
      case 'dependencies': {
        const direction = at.op === 'dependencies' ? 'from' : 'to'
        const packages = nodesOf(evaluate(at.packages, scope))
        const targets = new Set([...dependenciesOf(packages).values()].flat())
        if (direction === 'to') {
          add([...of('dependency'), ...of('dependencyGroup')].filter(isUnresolved))
        }
        const found = new Set<number>()
        const within = withinOf(at.within, scope)
        const readFrom = (walk: ReferenceWalk, cross: GraphCrossingEntry | undefined): void => {
          const paths = pathsOf(walk, walk.sources, [...targets], cross)
          if (direction === 'from') {
            add(paths.caveat(walk.sources))
          }
          for (const source of walk.sources) {
            const graph = paths.reading([source])
            for (const state of nearTargets(graph, targets, at.depth ?? Infinity, direction, within)) {
              const named = fieldsAt(doc, graph.states[state]?.[1] ?? -1)['package']
              if (typeof named === 'number') {
                found.add(named)
              }
            }
          }
        }
        readFrom(groups, at.cross)
        if (unreachedBound) {
          readFrom(unreached, undefined)
        }
        return { sort: 'nodes', nodes: sortedUnique(found) }
      }
      case 'variants': {
        const chosen = at.workspaces ? subjectsOf(evaluate(at.workspaces, scope)).paths : subjects.of('workspace')
        let readPaths: SubjectPath[]
        if (reads === 'memberDependency') {
          readPaths = subjects.of('memberDependency')
          const groupsOf = (workspace: number) =>
            numbers(fieldsAt(doc, workspace)['members']).flatMap(member => numbers(fieldsAt(doc, member)['dependencyGroups']))
          const chosenGroups = sortedUnique(chosen.flatMap(([, workspace = -1]) => groupsOf(workspace)))
          const chosenWorkspaces = sortedUnique(chosen.map(([, workspace = -1]) => workspace))
          add(pathsOf(groups, chosenGroups, [], undefined).caveat(chosenGroups))
          add(pathsOf(unreached, chosenWorkspaces, [], undefined).caveat(chosenWorkspaces))
        } else if (reads === 'directDependency') {
          const read = subjects.of('group').filter(([q, v]) => chosen.some(([p, w]) => q === p && v === w))
          readPaths = read.flatMap(path => numbers(fieldsAt(doc, path.at(-1) ?? -1)['direct']).map(d => [...path, d]))
          add(read.map(path => path.at(-1) ?? -1).filter(group => hides(group, 'direct')))
        } else {
          throw new Unanswerable()
        }
        const named = [...dependenciesOf(of('package'))]
        return {
          sort: 'answer',
          value: {
            sort: 'variants',
            listings: chosen.flatMap(([p = -1, w = -1]) => {
              const ends = new Set(
                readPaths
                  .filter(([q, v]) => q === p && v === w)
                  .map(path => path.at(-1) ?? -1),
              )
              return named
                .map(([pkg, dependencies]) => ({
                  workspace: [p, w],
                  package: pkg,
                  dependencies: dependencies.filter(dependency => ends.has(dependency)),
                }))
                .filter(variant => variant.dependencies.length > 1)
            }),
          },
        }
      }
      case 'explain': {
        const packages = nodesOf(evaluate(at.packages, scope))
        const sources = at.sources ? nodesOf(evaluate(at.sources, scope)) : of('member')
        const dependencies = dependenciesOf(packages)
        const all = sortedUnique([...dependencies.values()].flat())
        add(pathsOf(groups, sources, all, at.cross).caveat(sources))
        return {
          sort: 'answer',
          value: {
            sort: 'explain',
            listings: [...dependencies].flatMap(([pkg, targets]) => {
              const found = explained(sources, targets, at.cross, at.overlays)
              return found ? [{ package: pkg, ...found }] : []
            }),
          },
        }
      }
      default:
        throw new Error(`No reference for ${at.op}`)
    }
  }

  const selected = (
    op: 'count' | 'shortest' | 'all' | 'reaches' | 'graph' | 'components',
    k: number,
    paths: ReferencePaths,
    sources: readonly number[],
  ): unknown => {
    switch (op) {
      case 'count':
        return {
          sort: 'count',
          counts: sources.flatMap(source => {
            const found = paths.counts(source, MOST)
            if (!found) {
              throw new Unanswerable()
            }
            return [...found]
              .sort(([a], [b]) => a - b)
              .map(([target, count]) => ({ source, target, count: corpusCount(count) }))
          }),
        }
      case 'shortest':
      case 'all': {
        const listed = sources.flatMap(source => {
          const found = paths.listed(source, MOST)
          if (!found) {
            throw new Unanswerable()
          }
          return [...found].sort(([a], [b]) => a - b).map(([target, paths]) => ({ source, target, paths: paths.slice(0, k) }))
        })
        if (op === 'all') {
          return { sort: op, listings: placedPaths(listed).map(({ count, ...listing }) => ({ ...listing, count: corpusCount(count) })) }
        }
        const byTarget = listed.sort((a, b) => a.target - b.target || a.source - b.source)
        const chained = chainedPaths(byTarget.map(listing => listing.paths.map(path => path.states)))
        return { sort: op, listings: byTarget.map(({ source, target }, index) => ({ source, target, ...chained[index] })) }
      }
      case 'reaches':
        return {
          sort: 'reaches',
          reaches: sources.map(source => ({
            source,
            reaches: paths.reaches(source),
            unresolved: paths.unresolved(source).filter(node => !isIncomplete(node)),
            incomplete: paths.unresolved(source).filter(isIncomplete),
          })),
        }
      case 'graph':
        return { sort: 'graph', graphs: referenceGraphItems(paths, sources) }
      case 'components':
        return { sort: 'components', components: referenceComponents(sources.flatMap(source => paths.graph(source) ?? [])) }
    }
  }

  // Query language §5's explain: the states on a path, and the values their subjects agree with.
  const explained = (
    sources: readonly number[],
    targets: readonly number[],
    cross: GraphCrossingEntry | undefined,
    names: readonly string[],
  ) => {
    const { states, edges, crossings } = onPath(groups, sources, targets, cross)
    if (!states.length) {
      return undefined
    }
    const entering = new Map<number, Set<number>>()
    const enter = (group: number, member: number) => entering.set(group, (entering.get(group) ?? new Set()).add(member))
    const onGroups = new Set(states.map(([group]) => group))
    for (const source of sources) {
      if (type(source) === 'dependencyGroup' && onGroups.has(source)) {
        for (const member of of('member').filter(member => groups.enter(member).includes(source))) {
          enter(source, member)
        }
      }
      for (const group of type(source) === 'member' ? groups.enter(source) : []) {
        if (onGroups.has(group)) {
          enter(group, source)
        }
      }
    }
    for (const [group, member] of crossings) {
      enter(group, member)
    }
    const attributions: { state: number; overlay: string; subject: SubjectPath; value: unknown }[] = []
    const named = names.map(name => {
      const overlay = overlays.get(name)
      if (!overlay) {
        throw new Error(`No overlay ${name}`)
      }
      return { name, overlay, rank: new Map(subjects.of(overlay.kind).map((path, at) => [path.join(), at])) }
    })
    for (const [state, [group, node]] of states.entries()) {
      const members = entering.get(group) ?? new Set()
      const root = groups.roots(group).includes(node)
      for (const { name, overlay, rank } of named) {
        const agreeing = overlay.values.filter(([path]) => {
          if (!rank.has(path.join())) {
            return false
          }
          const last = path.at(-1) ?? -1
          const anchored =
            type(last) === 'dependency'
              ? last === node
              : root && (type(last) === 'dependencyGroup' ? last === group : members.has(last))
          return (
            anchored &&
            path.every(at => (type(at) === 'dependencyGroup' ? at === group : type(at) === 'member' ? members.has(at) : true))
          )
        })
        agreeing.sort(([a], [b]) => (rank.get(a.join()) ?? 0) - (rank.get(b.join()) ?? 0))
        for (const [subject, text] of agreeing) {
          attributions.push({ state, overlay: name, subject, value: JSON.parse(text) })
        }
      }
    }
    return { states, edges, attributions }
  }

  try {
    const value = evaluate(node, new Map())
    const problems = problemsOf(caveat)
    switch (value.sort) {
      case 'nodes':
        return { ok: true, value: { sort: 'nodes', nodes: value.nodes }, problems }
      case 'subjects':
        return { ok: true, value: { sort: 'subjects', kind: value.kind, subjects: value.paths }, problems }
      case 'answer':
        return { ok: true, value: value.value, problems }
      case 'paths':
        throw new Error('A query answers no bare paths')
    }
  } catch (error) {
    if (error instanceof Unanswerable) {
      return undefined
    }
    throw error
  }
}

function key(state: State): string {
  return state.join()
}

// §1's crossed reading graph: the states reachable from a source's roots that reach a target, the edges
// between them, and each crossing edge's entered group and member.
function onPath(
  walk: ReferenceWalk,
  sources: readonly number[],
  targets: readonly number[],
  cross: GraphCrossingEntry | undefined,
): { states: State[]; edges: [number, number][]; crossings: [number, number][] } {
  const next = (source: number, node: number): (readonly [State, number | undefined])[] => {
    const out: (readonly [State, number | undefined])[] = walk
      .steps(source, node)
      .map(child => [[source, child], undefined] as const)
    const into = cross === undefined ? undefined : walk.crossesInto(node)
    for (const entered of into === undefined ? [] : walk.enter(into)) {
      if (cross === 'all' || walk.name(entered) === walk.name(source)) {
        out.push(...walk.roots(entered).map(root => [[entered, root], into] as const))
      }
    }
    return out
  }
  const isSource = new Set(walk.sources)
  const forward = new Map<string, State>()
  const walking: State[] = []
  const visit = (state: State) => {
    if (!forward.has(key(state))) {
      forward.set(key(state), state)
      walking.push(state)
    }
  }
  for (const source of sources) {
    for (const group of isSource.has(source) ? [source] : walk.enter(source)) {
      walk.roots(group).forEach(root => visit([group, root]))
    }
  }
  const back = new Map<string, State[]>()
  for (let state = walking.pop(); state; state = walking.pop()) {
    for (const [to] of next(...state)) {
      back.set(key(to), [...(back.get(key(to)) ?? []), state])
      visit(to)
    }
  }
  const wanted = new Set(targets)
  const kept = new Map([...forward].filter(([, [, node]]) => wanted.has(node)))
  const leading = [...kept.values()]
  for (let state = leading.pop(); state; state = leading.pop()) {
    for (const from of back.get(key(state)) ?? []) {
      if (!kept.has(key(from))) {
        kept.set(key(from), from)
        leading.push(from)
      }
    }
  }
  const states = [...kept.values()].sort((a, b) => a[0] - b[0] || a[1] - b[1])
  const index = new Map(states.map((state, at) => [key(state), at]))
  const edges: [number, number][] = []
  const crossings: [number, number][] = []
  for (const [from, state] of states.entries()) {
    for (const [to, member] of next(...state)) {
      const at = index.get(key(to))
      if (at !== undefined) {
        edges.push([from, at])
        if (member !== undefined) {
          crossings.push([to[0], member])
        }
      }
    }
  }
  edges.sort((a, b) => a[0] - b[0] || a[1] - b[1])
  return { states, edges, crossings }
}
