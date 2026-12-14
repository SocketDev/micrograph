import type { MicroSBOMNodeInput, MicroSBOMStore } from '../../src/store/store.js'

type Flags = { unresolved?: true; incomplete?: true }

export type ViewDependency = ({ member: string } | { package: { id: string } }) & Flags & { dependsOn?: number[] }

export type ViewGroup = Flags & {
  name: string
  direct?: number[]
  replacements?: { from: number; to: number }[]
}

export type ViewMember = { key: string; package?: { id: string }; dependencyGroups?: ViewGroup[] }

export type ViewWorkspace = {
  root: string
  members: ViewMember[]
  dependencies?: ViewDependency[]
  unreached?: number[]
}

export type ViewProducer = { tool: string; source?: string; run?: string; workspaces: ViewWorkspace[] }

function nonEmpty<T>(list: T[]): T[] | undefined {
  return list.length > 0 ? list : undefined
}

function flags({ unresolved, incomplete }: Flags): Flags {
  return { ...(unresolved ? { unresolved } : {}), ...(incomplete ? { incomplete } : {}) }
}

// Each workspace numbers the dependencies it reaches in the order its text writes them (§6), and
// edges name them by that number.
export async function producersOf<P>(store: MicroSBOMStore<P>): Promise<ViewProducer[]> {
  const numbering = await store.numbering()
  const read = (node: number): MicroSBOMNodeInput<string> => store.readStored(node)
  const refused = (node: number, kind: string): never => {
    throw new Error(`Node ${node} is no ${kind}`)
  }
  const packageOf = (node: number) => {
    const stored = read(node)
    return stored.kind === 'package' ? { id: stored.id } : refused(node, 'package')
  }
  const memberOf = (node: number) => {
    const stored = read(node)
    return stored.kind === 'member' ? stored : refused(node, 'member')
  }
  const groupOf = (node: number) => {
    const stored = read(node)
    return stored.kind === 'dependencyGroup' ? stored : refused(node, 'dependency group')
  }
  const dependencyOf = (node: number) => {
    const stored = read(node)
    return stored.kind === 'dependency' ? stored : refused(node, 'dependency')
  }
  const replacementOf = (node: number) => {
    const stored = read(node)
    return stored.kind === 'replacement' ? stored : refused(node, 'replacement')
  }
  const workspaceOf = (node: number) => {
    const stored = read(node)
    return stored.kind === 'workspace' ? stored : refused(node, 'workspace')
  }

  const workspace = (node: number): ViewWorkspace => {
    const stored = workspaceOf(node)
    const members = stored.members.map(memberOf)
    const reached = new Set<number>(stored.unreached ?? [])
    for (const group of members.flatMap(member => (member.dependencyGroups ?? []).map(groupOf))) {
      for (const dependency of group.direct ?? []) {
        reached.add(dependency)
      }
      for (const replacement of group.replacements ?? []) {
        const { from, to } = replacementOf(replacement)
        reached.add(from).add(to)
      }
    }
    for (const dependency of reached) {
      for (const next of dependencyOf(dependency).dependsOn ?? []) {
        reached.add(next)
      }
    }
    const order = [...reached].sort((x, y) => numbering.position(x) - numbering.position(y))
    const numbered = new Map(order.map((dependency, at) => [dependency, at]))
    const index = (dependency: number) => numbered.get(dependency) ?? refused(dependency, 'dependency reached')
    const indices = (nodes: number[] | undefined) => nonEmpty((nodes ?? []).map(index).sort((x, y) => x - y))
    const group = (node: number): ViewGroup => {
      const { name, direct, replacements = [], ...listed } = groupOf(node)
      const indexed = indices(direct)
      const replaced = nonEmpty(
        replacements.map(replacementOf).map(({ from, to }) => ({ from: index(from), to: index(to) })).sort((x, y) => x.from - y.from),
      )
      return {
        name,
        ...flags(listed),
        ...(indexed ? { direct: indexed } : {}),
        ...(replaced ? { replacements: replaced } : {}),
      }
    }
    const member = ({ key, package: id, dependencyGroups = [] }: ReturnType<typeof memberOf>): ViewMember => {
      const groups = nonEmpty(dependencyGroups.map(group))
      return { key, ...(id === undefined ? {} : { package: packageOf(id) }), ...(groups ? { dependencyGroups: groups } : {}) }
    }
    const dependency = (node: number): ViewDependency => {
      const stored = dependencyOf(node)
      const dependsOn = indices(stored.dependsOn)
      const subject = stored.member === undefined ? { package: packageOf(stored.package) } : { member: memberOf(stored.member).key }
      return { ...subject, ...flags(stored), ...(dependsOn ? { dependsOn } : {}) }
    }
    const dependencies = nonEmpty(order.map(dependency))
    const unreached = indices(stored.unreached)
    return {
      root: memberOf(stored.root).key,
      members: members.map(member),
      ...(dependencies ? { dependencies } : {}),
      ...(unreached ? { unreached } : {}),
    }
  }

  const producers: ViewProducer[] = []
  for (let node = 0; node < store.size; node++) {
    const stored = read(node)
    if (stored.kind === 'producer') {
      const { tool, source, run } = stored
      producers.push({
        tool,
        ...(source === undefined ? {} : { source }),
        ...(run === undefined ? {} : { run }),
        workspaces: stored.workspaces.map(workspace),
      })
    }
  }
  return producers
}
