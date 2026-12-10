type Fields = { readonly [name: string]: unknown }

export type ReferenceComponent = {
  // Undefined when no reading of it is resolved.
  dependsOn: Set<string> | undefined
  unknown: boolean
}

export type ReferenceProjection = {
  readonly root: string
  readonly components: ReadonlyMap<string, ReferenceComponent>
}

function numbers(value: unknown): number[] {
  return Array.isArray(value) ? value.filter(item => typeof item === 'number') : []
}

export function referenceProjection(doc: readonly unknown[], workspaceAt: number): ReferenceProjection {
  const record = (at: number): Fields => {
    const found = doc[at]
    if (typeof found !== 'object' || found === null || Array.isArray(found)) {
      throw new Error(`No record at ${at}`)
    }
    return { ...found }
  }
  const text = (at: number, name: string) => {
    const value = record(at)[name]
    if (typeof value !== 'string') {
      throw new Error(`Record ${at} has no ${name}`)
    }
    return value
  }
  const memberRef = (member: number) => {
    const pkg = record(member)['package']
    return typeof pkg === 'number' ? text(pkg, 'id') : text(member, 'key')
  }
  const refOf = (dependency: number) => {
    const member = record(dependency)['member']
    if (typeof member === 'number') {
      return memberRef(member)
    }
    const pkg = record(dependency)['package']
    if (typeof pkg !== 'number') {
      throw new Error(`Dependency ${dependency} names no package or member`)
    }
    return text(pkg, 'id')
  }
  const components = new Map<string, ReferenceComponent>()
  const component = (ref: string) => {
    let found = components.get(ref)
    if (!found) {
      found = { dependsOn: undefined, unknown: false }
      components.set(ref, found)
    }
    return found
  }
  const reached = new Set<number>()
  const walk = (roots: readonly number[], replaced: ReadonlyMap<number, number>) => {
    const seen = new Set<number>()
    const pending = [...roots]
    for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
      if (seen.has(next)) {
        continue
      }
      seen.add(next)
      reached.add(next)
      for (const child of numbers(record(next)['dependsOn'])) {
        pending.push(replaced.get(child) ?? child)
      }
    }
  }
  const workspace = record(workspaceAt)
  for (const member of numbers(workspace['members'])) {
    const own = component(memberRef(member))
    own.dependsOn ??= new Set()
    for (const group of numbers(record(member)['dependencyGroups'])) {
      const direct = numbers(record(group)['direct'])
      for (const dependency of direct) {
        own.dependsOn.add(refOf(dependency))
      }
      const replaced = new Map<number, number>()
      for (const replacement of numbers(record(group)['replacements'])) {
        const from = record(replacement)['from']
        const to = record(replacement)['to']
        if (typeof from === 'number' && typeof to === 'number') {
          replaced.set(from, to)
        }
      }
      walk(direct, replaced)
    }
  }
  walk(numbers(workspace['unreached']), new Map())
  for (const dependency of reached) {
    const into = component(refOf(dependency))
    if (record(dependency)['unresolved'] === true) {
      into.unknown = true
      continue
    }
    into.dependsOn ??= new Set()
    for (const child of numbers(record(dependency)['dependsOn'])) {
      into.dependsOn.add(refOf(child))
    }
  }
  const root = workspace['root']
  if (typeof root !== 'number') {
    throw new Error('The workspace has no root')
  }
  return { root: memberRef(root), components }
}

export function workspaceSubjects(doc: readonly unknown[]): [number, number][] {
  const subjects: [number, number][] = []
  for (const [at, found] of doc.entries()) {
    if (typeof found === 'object' && found !== null && 'type' in found && found.type === 'producer' && 'workspaces' in found) {
      for (const workspace of numbers(found.workspaces)) {
        subjects.push([at, workspace])
      }
    }
  }
  return subjects
}
