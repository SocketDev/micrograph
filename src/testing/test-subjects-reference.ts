import { fieldsAt, numbers } from './test-walk-reference.js'

export type SubjectPath = readonly number[]

export type SubjectKind =
  | 'producer'
  | 'workspace'
  | 'member'
  | 'group'
  | 'use'
  | 'memberDependency'
  | 'package'
  | 'producerPackage'

export const SUBJECT_KINDS: readonly SubjectKind[] = [
  'producer',
  'workspace',
  'member',
  'group',
  'use',
  'memberDependency',
  'package',
  'producerPackage',
]

export function isSubjectKind(kind: string): kind is SubjectKind {
  return SUBJECT_KINDS.some(each => each === kind)
}

type LiftForm = 'end' | 'level' | 'reach' | 'name'

// Query language §5's lifts of MicroSBOM.
const LIFTS: readonly (readonly [from: SubjectKind, to: SubjectKind, form: LiftForm])[] = [
  ['use', 'group', 'end'],
  ['group', 'member', 'end'],
  ['member', 'workspace', 'end'],
  ['workspace', 'producer', 'end'],
  ['memberDependency', 'member', 'end'],
  ['producerPackage', 'producer', 'end'],
  ['use', 'memberDependency', 'level'],
  ['use', 'producerPackage', 'reach'],
  ['use', 'package', 'name'],
  ['memberDependency', 'package', 'name'],
  ['member', 'package', 'name'],
]

type ReferenceSubjects = {
  of(kind: SubjectKind): SubjectPath[]
  /** The lift from one kind to another (§1), or undefined where none joins them. */
  lift(from: SubjectKind, to: SubjectKind): ((path: SubjectPath) => SubjectPath | undefined) | undefined
  /** The forms of that lift's chain. */
  chain(from: SubjectKind, to: SubjectKind): readonly LiftForm[] | undefined
}

/** RS §8's subjects of a document, in its order, and query language §1's lifts between them, by brute force. */
export function referenceSubjects(doc: readonly unknown[]): ReferenceSubjects {
  const type = (at: number) => fieldsAt(doc, at)['type']
  const list = (at: number, slot: string) => numbers(fieldsAt(doc, at)[slot])
  const one = (at: number, slot: string): number | undefined => {
    const value = fieldsAt(doc, at)[slot]
    return typeof value === 'number' ? value : undefined
  }
  const block = (kind: string) => doc.flatMap((_, at) => (type(at) === kind ? [at] : []))

  const walk = (roots: readonly number[], rewrite: ReadonlyMap<number, number>): number[] => {
    const seen = new Set<number>()
    const order: number[] = []
    const stack: number[][] = [[...roots].reverse()]
    for (let top = stack.at(-1); top !== undefined; top = stack.at(-1)) {
      const node = top.pop()
      if (node === undefined) {
        stack.pop()
        continue
      }
      if (seen.has(node)) {
        continue
      }
      seen.add(node)
      order.push(node)
      stack.push(list(node, 'dependsOn').map(child => rewrite.get(child) ?? child).reverse())
    }
    return order
  }
  const rewriteOf = (group: number) =>
    new Map(
      list(group, 'replacements').flatMap(pair => {
        const from = one(pair, 'from')
        const to = one(pair, 'to')
        return from === undefined || to === undefined ? [] : [[from, to] as const]
      }),
    )
  const groupWalk = (group: number) => walk(list(group, 'direct'), rewriteOf(group))
  const below = (paths: readonly SubjectPath[], next: (at: number) => readonly number[]) =>
    paths.flatMap(path => next(path.at(-1) ?? -1).map(at => [...path, at]))

  const producers = block('producer').map(p => [p])
  const workspaces = below(producers, p => list(p, 'workspaces'))
  const members = below(workspaces, w => list(w, 'members'))
  const groups = below(members, m => list(m, 'dependencyGroups'))
  const uses = below(groups, groupWalk)
  const memberDependencies = members.flatMap(([p = -1, w = -1, m = -1]) => {
    const read = [...list(m, 'dependencyGroups').flatMap(groupWalk), ...walk(list(w, 'unreached'), new Map())]
    return [...new Set(read)].map(d => [p, w, m, d])
  })
  const packages = block('package').map(k => [k])
  const producerPackages = producers.flatMap(([p = -1]) => {
    const found = new Set<number>()
    for (const w of list(p, 'workspaces')) {
      const roots = [...list(w, 'unreached')]
      for (const m of list(w, 'members')) {
        const own = one(m, 'package')
        if (own !== undefined) {
          found.add(own)
        }
        for (const g of list(m, 'dependencyGroups')) {
          roots.push(...list(g, 'direct'))
          for (const pair of list(g, 'replacements')) {
            roots.push(...[one(pair, 'from'), one(pair, 'to')].filter(at => at !== undefined))
          }
        }
      }
      for (const d of walk(roots, new Map())) {
        const named = one(d, 'package')
        if (named !== undefined) {
          found.add(named)
        }
      }
    }
    return [...found].sort((a, b) => a - b).map(k => [p, k])
  })
  const subjects: Record<SubjectKind, SubjectPath[]> = {
    producer: producers,
    workspace: workspaces,
    member: members,
    group: groups,
    use: uses,
    memberDependency: memberDependencies,
    package: packages,
    producerPackage: producerPackages,
  }

  const step = (form: LiftForm, path: SubjectPath): SubjectPath | undefined => {
    const last = path.at(-1) ?? -1
    switch (form) {
      case 'end':
        return path.slice(0, -1)
      case 'level':
        return [...path.slice(0, -2), last]
      case 'reach': {
        const named = one(last, 'package')
        return named === undefined ? undefined : [path[0] ?? -1, named]
      }
      case 'name': {
        const named = one(last, 'package')
        return named === undefined ? undefined : [named]
      }
    }
  }
  // The shortest chain, a chain of end lifts alone first.
  const chain = (from: SubjectKind, to: SubjectKind): LiftForm[] | undefined => {
    for (const forms of [['end'], ['end', 'level', 'reach', 'name']]) {
      const reached = new Map<SubjectKind, LiftForm[]>([[from, []]])
      for (let layer: SubjectKind[] = [from]; layer.length; ) {
        const next: SubjectKind[] = []
        for (const kind of layer) {
          for (const [source, target, form] of LIFTS) {
            if (source === kind && forms.includes(form) && !reached.has(target)) {
              reached.set(target, [...(reached.get(kind) ?? []), form])
              next.push(target)
            }
          }
        }
        layer = next
      }
      const found = reached.get(to)
      if (found !== undefined && from !== to) {
        return found
      }
    }
    return undefined
  }
  return {
    of: kind => subjects[kind],
    chain,
    lift(from, to) {
      const forms = chain(from, to)
      if (forms === undefined) {
        return undefined
      }
      return path => {
        let at: SubjectPath | undefined = path
        for (const form of forms) {
          at = at === undefined ? undefined : step(form, at)
        }
        return at
      }
    },
  }
}
