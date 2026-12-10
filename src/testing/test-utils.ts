import { RICH_SBOM_HEADER } from '../format/document.js'
import { RichSBOMStore } from '../store/store.js'

import type { RichSBOM } from '../format/document.js'
import type { GraphQueryResult, GraphQueryValue } from '../query/graph-query.js'
import type { RichSBOMBatch, RichSBOMNodeInput } from '../store/store.js'

type Node = RichSBOMNodeInput<string>

export type Adder = { add(node: Node): number }

export function answered(result: GraphQueryResult): {
  value: GraphQueryValue
  caveat: readonly number[]
} {
  if (!result.ok) {
    throw new Error(`${result.error.kind}: ${result.error.message}`)
  }
  return {
    value: result.value,
    caveat: result.problems.flatMap(problem => problem.nodes),
  }
}

export function identity(id: string): string {
  return id
}

export function nameOf(id: string): string {
  return id.slice(id.lastIndexOf('/') + 1)
}

export function newStore(): RichSBOMStore<string> {
  return new RichSBOMStore(identity)
}

export function pkg(id: string): Node {
  return { kind: 'package', id }
}

export function dep(pkg: number, ...dependsOn: number[]): Node {
  return dependsOn.length
    ? { kind: 'dependency', package: pkg, dependsOn }
    : { kind: 'dependency', package: pkg }
}

export function unresolvedDep(pkg: number): Node {
  return { kind: 'dependency', package: pkg, unresolved: true }
}

export function moduleDep(member: number, ...dependsOn: number[]): Node {
  return dependsOn.length
    ? { kind: 'dependency', member, dependsOn }
    : { kind: 'dependency', member }
}

export const FAILUREACCESS =
  'pkg:maven/com.google.guava/failureaccess@1.0.2?ext=jar'
export const GUAVA = 'pkg:maven/com.google.guava/guava@33.0.0-jre?ext=jar'
export const MODULE_A = 'pkg:maven/org.example/a@1.0'

// Modules a and b share a parent. a uses guava, which uses failureaccess,
// in its main and test groups; b uses guava and module a.
export function reactor(store: RichSBOMStore<string>) {
  const failureaccess = store.add(pkg(FAILUREACCESS))
  const guava = store.add(pkg(GUAVA))
  const aPackage = store.add(pkg(MODULE_A))
  const usesFailureaccess = store.add(dep(failureaccess))
  const usesGuava = store.add(dep(guava, usesFailureaccess))
  const aMain = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesGuava],
  })
  const aTest = store.add({
    kind: 'dependencyGroup',
    name: 'test',
    direct: [usesGuava],
  })
  const a = store.add({
    kind: 'member',
    key: 'org.example:a',
    package: aPackage,
    dependencyGroups: [aMain, aTest],
  })
  const usesA = store.add(moduleDep(a))
  const bMain = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesGuava, usesA],
  })
  const b = store.add({
    kind: 'member',
    key: 'org.example:b',
    dependencyGroups: [bMain],
  })
  const parent = store.add({ kind: 'member', key: 'org.example:parent' })
  const workspace = store.add({
    kind: 'workspace',
    root: parent,
    members: [parent, a, b],
  })
  const producer = store.add({
    kind: 'producer',
    tool: 'maven',
    source: 'pom.xml',
    workspaces: [workspace],
  })
  return {
    store,
    producer,
    workspace,
    parent,
    a,
    b,
    aMain,
    aTest,
    bMain,
    usesFailureaccess,
    usesGuava,
    usesA,
    failureaccess,
    guava,
    aPackage,
  }
}

// The reactor's document, its members in the order the workspace lists them.
export function reactorRecords(): RichSBOM {
  return [
    RICH_SBOM_HEADER,
    { type: 'package', id: FAILUREACCESS },
    { type: 'package', id: GUAVA },
    { type: 'package', id: MODULE_A },
    { type: 'dependency', package: 1 },
    { type: 'dependency', package: 2, dependsOn: [4] },
    { type: 'dependency', member: 11 },
    { type: 'dependencyGroup', name: 'main', direct: [5] },
    { type: 'dependencyGroup', name: 'test', direct: [5] },
    { type: 'dependencyGroup', name: 'main', direct: [5, 6] },
    { type: 'member', key: 'org.example:parent' },
    { type: 'member', key: 'org.example:a', package: 3, dependencyGroups: [7, 8] },
    { type: 'member', key: 'org.example:b', dependencyGroups: [9] },
    { type: 'workspace', root: 10, members: [10, 11, 12] },
    { type: 'producer', tool: 'maven', source: 'pom.xml', workspaces: [13] },
  ]
}

// Another producer, whose one member uses guava in groups of these names.
export function guavaUser(store: RichSBOMStore<string>, groups: string[]) {
  const guava = store.add(pkg(GUAVA))
  const usesGuava = store.add(dep(guava))
  const consumer = store.add({
    kind: 'member',
    key: 'consumer',
    dependencyGroups: groups.map(name =>
      store.add({ kind: 'dependencyGroup', name, direct: [usesGuava] }),
    ),
  })
  const workspace = store.add({
    kind: 'workspace',
    root: consumer,
    members: [consumer],
  })
  const producer = store.add({
    kind: 'producer',
    tool: 'gradle',
    source: 'consumer',
    workspaces: [workspace],
  })
  return { store, producer, workspace, consumer, guava }
}

// A workspace whose members a and b depend on each other as modules.
export function mutualWorkspace(batch: RichSBOMBatch<string>) {
  const a = batch.reserve()
  const b = batch.reserve()
  const usesA = batch.add(moduleDep(a))
  const usesB = batch.add(moduleDep(b))
  const aMain = batch.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesB],
  })
  const bMain = batch.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesA],
  })
  batch.define(a, { kind: 'member', key: 'a', dependencyGroups: [aMain] })
  batch.define(b, { kind: 'member', key: 'b', dependencyGroups: [bMain] })
  const workspace = batch.add({ kind: 'workspace', root: a, members: [a, b] })
  return { workspace, a, b, aMain, bMain, usesA, usesB }
}

export async function mutualModules(
  store: RichSBOMStore<string>,
  source: string,
) {
  const batch = store.batch()
  const { workspace, ...nodes } = mutualWorkspace(batch)
  const producer = batch.add({
    kind: 'producer',
    tool: 'maven',
    source,
    workspaces: [workspace],
  })
  const node = await batch.commit()
  return {
    store,
    producer: node(producer),
    workspace: node(workspace),
    a: node(nodes.a),
    b: node(nodes.b),
    aMain: node(nodes.aMain),
    bMain: node(nodes.bMain),
    usesA: node(nodes.usesA),
    usesB: node(nodes.usesB),
  }
}

// A producer whose one member app has a main group, and a test group if
// given, of these direct dependencies.
export function app(
  to: Adder,
  main: number[],
  { test, source = '.' }: { test?: number[]; source?: string } = {},
): void {
  const groups = [to.add({ kind: 'dependencyGroup', name: 'main', direct: main })]
  if (test) {
    groups.push(to.add({ kind: 'dependencyGroup', name: 'test', direct: test }))
  }
  const member = to.add({ kind: 'member', key: 'app', dependencyGroups: groups })
  const workspace = to.add({ kind: 'workspace', root: member, members: [member] })
  to.add({ kind: 'producer', tool: 'maven', source, workspaces: [workspace] })
}

// Members app and lib both depend on a, which brings in b, but b brings in
// c@1 for app and c@2 for lib: lib's group replaces b.
export function replaced(store: RichSBOMStore<string>) {
  const a = store.add(pkg('pkg:maven/x/a'))
  const b = store.add(pkg('pkg:maven/x/b'))
  const c1 = store.add(pkg('pkg:maven/x/c@1'))
  const c2 = store.add(pkg('pkg:maven/x/c@2'))
  const usesC1 = store.add(dep(c1))
  const bOnC1 = store.add(dep(b, usesC1))
  const usesA = store.add(dep(a, bOnC1))
  const usesC2 = store.add(dep(c2))
  const bOnC2 = store.add(dep(b, usesC2))
  const replacement = store.add({ kind: 'replacement', from: bOnC1, to: bOnC2 })
  const appMain = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesA],
  })
  const libMain = store.add({
    kind: 'dependencyGroup',
    name: 'main',
    direct: [usesA],
    replacements: [replacement],
  })
  const app = store.add({
    kind: 'member',
    key: 'app',
    dependencyGroups: [appMain],
  })
  const lib = store.add({
    kind: 'member',
    key: 'lib',
    dependencyGroups: [libMain],
  })
  const workspace = store.add({
    kind: 'workspace',
    root: app,
    members: [app, lib],
  })
  const producer = store.add({
    kind: 'producer',
    tool: 'maven',
    source: '.',
    workspaces: [workspace],
  })
  return {
    store,
    producer,
    workspace,
    app,
    lib,
    appMain,
    libMain,
    replacement,
    usesA,
    bOnC1,
    usesC1,
    bOnC2,
    usesC2,
    a,
    b,
    c1,
    c2,
  }
}

// The document replaced() writes.
export function replacedRecords(): RichSBOM {
  return [
    RICH_SBOM_HEADER,
    { type: 'package', id: 'pkg:maven/x/a' },
    { type: 'package', id: 'pkg:maven/x/b' },
    { type: 'package', id: 'pkg:maven/x/c@1' },
    { type: 'package', id: 'pkg:maven/x/c@2' },
    { type: 'dependency', package: 3 },
    { type: 'dependency', package: 2, dependsOn: [5] },
    { type: 'dependency', package: 1, dependsOn: [6] },
    { type: 'dependency', package: 4 },
    { type: 'dependency', package: 2, dependsOn: [8] },
    { type: 'replacement', from: 6, to: 9 },
    { type: 'dependencyGroup', name: 'main', direct: [7] },
    { type: 'dependencyGroup', name: 'main', direct: [7], replacements: [10] },
    { type: 'member', key: 'app', dependencyGroups: [11] },
    { type: 'member', key: 'lib', dependencyGroups: [12] },
    { type: 'workspace', root: 13, members: [13, 14] },
    { type: 'producer', tool: 'maven', source: '.', workspaces: [15] },
  ]
}
