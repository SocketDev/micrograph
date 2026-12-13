import { compareCodeUnits, isJsonObject, isJsonValue } from '../util/canonical-json.js'
import { iJsonBreakNow } from '../util/i-json.js'
import { GRAPH_MAX_VALUE_DEPTH, graphDeepValueError } from '../overlay/overlay-records.js'
import { graphScopedSpec, isGraphDeclaredValue } from '../overlay/overlay-registry.js'
import { EVERY_LIST_UNORDERED, rankUnordered } from '../util/unordered-json.js'
import { SPDX_OVERLAYS, SPDX_PACKAGE_MEMBERS, SPDX_PACKAGE_VALUE_MEMBERS, spdxPackageOverlay } from './spdx-overlays.js'

import type { SingleMemberDependencies } from '../lockfile/lockfile.js'
import type { JsonValue } from '../util/canonical-json.js'
import type { SPDXOverlayValues } from './spdx-overlays.generated.js'

export const SPDX_VERSION = 'SPDX-2.3'
export const SPDX_DOCUMENT_ID = 'SPDXRef-DOCUMENT'
export const SPDX_ID_PATTERN = /^SPDXRef-[A-Za-z0-9.-]+$/
export const SPDX_NONE = 'NONE'
export const SPDX_NOASSERTION = 'NOASSERTION'

export type SPDXRule =
  | 'notSPDX'
  | 'spdxVersion'
  | 'malformed'
  | 'unknownMember'
  | 'duplicateSpdxId'
  | 'unknownElement'
  | 'notRead'
  | 'unwritable'

export class SPDXError extends Error {
  constructor(
    readonly rule: SPDXRule,
    message: string,
  ) {
    super(message)
    this.name = 'SPDXError'
  }
}

export type SPDXJsonObject = { readonly [name: string]: JsonValue }

export type SPDXPackage = {
  readonly spdxId: string
  readonly members: SPDXJsonObject
}

// A package's relationships stating its dependencies, and the packages of the document they name.
export type SPDXDependencies = {
  readonly statements: readonly SPDXJsonObject[]
  readonly dependsOn: readonly string[]
}

// `relationships` are those stating no package's dependencies.
export type SPDXDocument = {
  readonly rest: SPDXJsonObject
  readonly namespace: string
  // The packages the document describes, ascending.
  readonly roots: readonly string[]
  readonly packages: readonly SPDXPackage[]
  readonly dependencies: ReadonlyMap<string, SPDXDependencies>
  readonly relationships: readonly SPDXJsonObject[]
}

// From the SPDX 2.3 JSON schema; the relationship types are section 11.1's.
const DOCUMENT_MEMBERS: ReadonlySet<string> = new Set([
  'SPDXID',
  'annotations',
  'comment',
  'creationInfo',
  'dataLicense',
  'externalDocumentRefs',
  'hasExtractedLicensingInfos',
  'name',
  'revieweds',
  'spdxVersion',
  'documentNamespace',
  'documentDescribes',
  'packages',
  'files',
  'snippets',
  'relationships',
])

const PACKAGE_MEMBERS: ReadonlySet<string> = new Set(SPDX_PACKAGE_MEMBERS)
const REQUIRED_PACKAGE_MEMBERS: ReadonlySet<string> = new Set(['name', 'downloadLocation'])

const RELATIONSHIP_MEMBERS: ReadonlySet<string> = new Set([
  'spdxElementId',
  'comment',
  'relatedSpdxElement',
  'relationshipType',
])

const RELATIONSHIP_TYPES: ReadonlySet<string> = new Set([
  'AMENDS',
  'ANCESTOR_OF',
  'BUILD_DEPENDENCY_OF',
  'BUILD_TOOL_OF',
  'CONTAINED_BY',
  'CONTAINS',
  'COPY_OF',
  'DATA_FILE_OF',
  'DEPENDENCY_MANIFEST_OF',
  'DEPENDENCY_OF',
  'DEPENDS_ON',
  'DESCENDANT_OF',
  'DESCRIBED_BY',
  'DESCRIBES',
  'DEV_DEPENDENCY_OF',
  'DEV_TOOL_OF',
  'DISTRIBUTION_ARTIFACT',
  'DOCUMENTATION_OF',
  'DYNAMIC_LINK',
  'EXAMPLE_OF',
  'EXPANDED_FROM_ARCHIVE',
  'FILE_ADDED',
  'FILE_DELETED',
  'FILE_MODIFIED',
  'GENERATED_FROM',
  'GENERATES',
  'HAS_PREREQUISITE',
  'METAFILE_OF',
  'OPTIONAL_COMPONENT_OF',
  'OPTIONAL_DEPENDENCY_OF',
  'OTHER',
  'PACKAGE_OF',
  'PATCH_APPLIED',
  'PATCH_FOR',
  'PREREQUISITE_FOR',
  'PROVIDED_DEPENDENCY_OF',
  'REQUIREMENT_DESCRIPTION_FOR',
  'RUNTIME_DEPENDENCY_OF',
  'SPECIFICATION_FOR',
  'STATIC_LINK',
  'TEST_CASE_OF',
  'TEST_DEPENDENCY_OF',
  'TEST_OF',
  'TEST_TOOL_OF',
  'VARIANT_OF',
])

const DEPENDENCY_OF_TYPES: ReadonlySet<string> = new Set([
  'DEPENDENCY_OF',
  'BUILD_DEPENDENCY_OF',
  'DEV_DEPENDENCY_OF',
  'OPTIONAL_DEPENDENCY_OF',
  'PROVIDED_DEPENDENCY_OF',
  'TEST_DEPENDENCY_OF',
  'RUNTIME_DEPENDENCY_OF',
])

function malformed(message: string): never {
  throw new SPDXError('malformed', message)
}

function objectOf(value: JsonValue | undefined, where: string): SPDXJsonObject {
  return isJsonObject(value) ? value : malformed(`${where} is not an object`)
}

function listOf(value: JsonValue | undefined, where: string): readonly JsonValue[] {
  if (value === undefined) {
    return []
  }
  return Array.isArray(value) ? value : malformed(`${where} is not a list`)
}

function stringOf(value: JsonValue | undefined, where: string): string {
  return typeof value === 'string' && value !== '' ? value : malformed(`${where} is not a string`)
}

function knownMembers(object: SPDXJsonObject, known: ReadonlySet<string>, where: string): void {
  for (const name of Object.keys(object)) {
    if (!known.has(name)) {
      throw new SPDXError('unknownMember', `${where} has a member ${name} the SPDX 2.3 schema does not define`)
    }
  }
}

function isSPDXFormat(json: JsonValue): json is SPDXJsonObject {
  return isJsonObject(json) && typeof json['spdxVersion'] === 'string'
}

/** Checks what the core holds; every other member is kept as the document gives it. */
export function parseSPDX(input: unknown): SPDXDocument {
  if (!isJsonValue(input)) {
    return malformed('The document holds a value JSON cannot')
  }
  const broken = iJsonBreakNow(input)
  if (broken) {
    return malformed(`The document ${broken}`)
  }
  checkMembers(input)
  // SPDX gives no list an order, so equivalent documents read alike.
  const json = rankUnordered([input], EVERY_LIST_UNORDERED)[0]?.value
  if (!isJsonObject(json)) {
    return malformed('The document is not an object')
  }
  return structureOf(json)
}

/** `parseSPDX` for a document whose lists' order does not matter to the caller. */
export function parseSPDXUnranked(json: SPDXJsonObject): SPDXDocument {
  checkMembers(json)
  return structureOf(json)
}

function checkMembers(input: JsonValue): asserts input is SPDXJsonObject {
  if (!isSPDXFormat(input)) {
    throw new SPDXError('notSPDX', 'Not an SPDX JSON document')
  }
  if (input['spdxVersion'] !== SPDX_VERSION) {
    throw new SPDXError('spdxVersion', `SPDX version ${String(input['spdxVersion'])} is not ${SPDX_VERSION}`)
  }
  knownMembers(input, DOCUMENT_MEMBERS, 'The document')
  for (const [index, value] of listOf(input['packages'], 'packages').entries()) {
    const pkg = objectOf(value, 'An element of packages')
    knownMembers(pkg, PACKAGE_MEMBERS, 'An element of packages')
    const named = typeof pkg['SPDXID'] === 'string' ? pkg['SPDXID'] : `packages[${index}]`
    for (const member of SPDX_PACKAGE_VALUE_MEMBERS) {
      const held = pkg[member]
      if (held === undefined) {
        if (REQUIRED_PACKAGE_MEMBERS.has(member)) {
          malformed(`Package ${named} has no ${member}, which the SPDX 2.3 schema requires`)
        }
      } else if (!isGraphDeclaredValue(SPDX_OVERLAYS[spdxPackageOverlay(member)], held)) {
        malformed(`Package ${named}'s ${member} has a value the SPDX 2.3 schema refuses`)
      }
    }
  }
  for (const value of listOf(input['relationships'], 'relationships')) {
    knownMembers(objectOf(value, 'An element of relationships'), RELATIONSHIP_MEMBERS, 'An element of relationships')
  }
}

type Stated = {
  readonly statements: SPDXJsonObject[]
  readonly dependsOn: Set<string>
}

function structureOf(json: SPDXJsonObject): SPDXDocument {
  const { packages: packageList, relationships: relationshipList, ...rest } = json
  if (rest['SPDXID'] !== SPDX_DOCUMENT_ID) {
    return malformed(`The document's SPDXID is not ${SPDX_DOCUMENT_ID}`)
  }
  const namespace = stringOf(rest['documentNamespace'], 'documentNamespace')
  if (namespace.includes('#')) {
    return malformed('documentNamespace holds a #')
  }

  const ids = new Set<string>([SPDX_DOCUMENT_ID])
  const element = (id: string) => {
    if (!SPDX_ID_PATTERN.test(id)) {
      return malformed(`${id} is not an SPDXID: "SPDXRef-" and letters, numbers, "." or "-" (7.2, 8.2, 9.2)`)
    }
    if (ids.has(id)) {
      throw new SPDXError('duplicateSpdxId', `Two elements have SPDXID ${id}`)
    }
    ids.add(id)
  }
  const packages: SPDXPackage[] = []
  const stated = new Map<string, Stated>()
  for (const value of listOf(packageList, 'packages')) {
    const { SPDXID, ...members } = objectOf(value, 'A package')
    const spdxId = stringOf(SPDXID, 'A package SPDXID')
    element(spdxId)
    packages.push({ spdxId, members })
    stated.set(spdxId, { statements: [], dependsOn: new Set() })
  }
  for (const list of ['files', 'snippets']) {
    for (const value of listOf(rest[list], list)) {
      element(stringOf(objectOf(value, `An element of ${list}`)['SPDXID'], `An SPDXID in ${list}`))
    }
  }
  // An element of this document or another (6.6), or a keyword 11.1 allows on the right.
  const known = (id: string, where: () => string) => {
    if (!ids.has(id) && !id.startsWith('DocumentRef-') && id !== SPDX_NONE && id !== SPDX_NOASSERTION) {
      throw new SPDXError('unknownElement', `${where()} names ${id}, which no element of the document has`)
    }
    return id
  }

  const relationships: SPDXJsonObject[] = []
  const described = new Set<string>()
  for (const value of listOf(relationshipList, 'relationships')) {
    const relationship = objectOf(value, 'A relationship')
    const a = stringOf(relationship['spdxElementId'], 'A relationship spdxElementId')
    const b = stringOf(relationship['relatedSpdxElement'], 'A relationship relatedSpdxElement')
    const type = stringOf(relationship['relationshipType'], 'A relationshipType')
    if (!RELATIONSHIP_TYPES.has(type)) {
      return malformed(`${type} is no SPDX 2.3 relationship type`)
    }
    if (a === SPDX_NONE || a === SPDX_NOASSERTION) {
      return malformed(`A relationship's spdxElementId is ${a}, which only its relatedSpdxElement may be`)
    }
    const [from, to] = type === 'DEPENDS_ON' ? [a, b] : DEPENDENCY_OF_TYPES.has(type) ? [b, a] : []
    if (from !== undefined && to !== undefined) {
      const of = stated.get(from)
      const onPackage = stated.has(to)
      if (!onPackage) {
        known(to, () => `A dependency of ${from}`)
      }
      if (of !== undefined) {
        of.statements.push(relationship)
        if (onPackage) {
          of.dependsOn.add(to)
        }
        continue
      }
      known(from, () => `A dependency on ${to}`)
    } else if (type === 'DESCRIBES' && a === SPDX_DOCUMENT_ID) {
      described.add(known(b, () => 'A DESCRIBES relationship'))
    } else if (type === 'DESCRIBED_BY' && b === SPDX_DOCUMENT_ID) {
      described.add(known(a, () => 'A DESCRIBED_BY relationship'))
    }
    relationships.push(relationship)
  }

  for (const value of listOf(rest['documentDescribes'], 'documentDescribes')) {
    described.add(known(stringOf(value, 'A documentDescribes entry'), () => 'documentDescribes'))
  }
  const roots = [...described].filter(id => stated.has(id)).sort(compareCodeUnits)

  const dependencies = new Map<string, SPDXDependencies>()
  for (const [spdxId, { statements, dependsOn }] of stated) {
    dependencies.set(spdxId, { statements, dependsOn: [...dependsOn] })
  }
  const tooDeep = (name: keyof SPDXOverlayValues & string, value: JsonValue, what: string) => {
    if (graphDeepValueError(name, graphScopedSpec(SPDX_OVERLAYS, name), value)) {
      malformed(`${what} deeper than ${GRAPH_MAX_VALUE_DEPTH}`)
    }
  }
  tooDeep('spdx.document', rest, "The document's members nest")
  tooDeep('spdx.relationships', relationships, "The document's relationships nest")
  for (const { spdxId, members } of packages) {
    for (const member of SPDX_PACKAGE_VALUE_MEMBERS) {
      const value = members[member]
      if (value !== undefined) {
        tooDeep(spdxPackageOverlay(member), value, `The ${member} of ${spdxId} nests`)
      }
    }
  }
  for (const [spdxId, { statements }] of dependencies) {
    tooDeep('spdx.dependencies', statements, `The dependency relationships of ${spdxId} nest`)
  }
  return { rest, namespace, roots, packages, dependencies, relationships }
}

/**
 * A package's readings: what its relationships list, unresolved beside
 * `NOASSERTION`, and none where it `DEPENDS_ON NONE` beside others.
 */
export function spdxReadings({ statements, dependsOn }: SPDXDependencies): SingleMemberDependencies[] {
  let none = false
  let unresolved = false
  for (const { relatedSpdxElement } of statements) {
    none ||= relatedSpdxElement === SPDX_NONE
    unresolved ||= relatedSpdxElement === SPDX_NOASSERTION
  }
  const stated: SingleMemberDependencies = unresolved ? { dependsOn, unresolved: true } : { dependsOn }
  return none && (unresolved || dependsOn.length) ? [stated, { dependsOn: [] }] : [stated]
}

/** The package the root member is: the one the document describes, if it describes one package alone. */
export function spdxRoot({ roots }: SPDXDocument): string | undefined {
  return roots.length === 1 ? roots[0] : undefined
}

export function spdxDependsOn(spdxId: string, related: string): SPDXJsonObject {
  return { spdxElementId: spdxId, relationshipType: 'DEPENDS_ON', relatedSpdxElement: related }
}

// NONE only beside other readings: alone, an empty complete reading is no relationship at all.
export function spdxGraphStatements(spdxId: string, readings: readonly SingleMemberDependencies[]): SPDXJsonObject[] {
  const targets = new Set<string>()
  let none = false
  let noAssertion = false
  for (const { dependsOn, unresolved } of readings) {
    none ||= !unresolved && !dependsOn.length
    dependsOn.forEach(target => targets.add(target))
    noAssertion ||= unresolved === true
  }
  const statements = [...targets].map(target => spdxDependsOn(spdxId, target))
  if (noAssertion) {
    statements.push(spdxDependsOn(spdxId, SPDX_NOASSERTION))
  }
  if (none && readings.length > 1) {
    statements.push(spdxDependsOn(spdxId, SPDX_NONE))
  }
  return statements
}

/** Whether a package's relationships are exactly those `spdxGraphStatements` writes for its readings. */
export function spdxStatesOnlyTheGraph(spdxId: string, dependencies: SPDXDependencies): boolean {
  const plain = new Map(spdxGraphStatements(spdxId, spdxReadings(dependencies)).map(statement => [statement['relatedSpdxElement'], statement]))
  if (plain.size !== dependencies.statements.length) {
    return false
  }
  for (const statement of dependencies.statements) {
    const target = statement['relatedSpdxElement']
    const expected = typeof target === 'string' ? plain.get(target) : undefined
    const keys = expected ? Object.keys(expected) : []
    if (!expected || Object.keys(statement).length !== keys.length || keys.some(key => statement[key] !== expected[key])) {
      return false
    }
    plain.delete(target)
  }
  return plain.size === 0
}

export function spdxJson(doc: SPDXDocument): SPDXJsonObject {
  const packages = [...doc.packages].sort((x, y) => compareCodeUnits(x.spdxId, y.spdxId))
  const relationships = [
    ...doc.relationships,
    ...packages.flatMap(({ spdxId }) => doc.dependencies.get(spdxId)?.statements ?? []),
  ]
  return {
    ...doc.rest,
    packages: packages.map(({ spdxId, members }) => ({ SPDXID: spdxId, ...members })),
    ...(relationships.length ? { relationships } : {}),
  }
}
