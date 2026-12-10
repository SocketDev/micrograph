import { compareCodeUnits, isJsonValue } from '../util/canonical-json.js'
import {
  CYCLONEDX_COMPONENT_MEMBERS,
  CYCLONEDX_OVERLAYS,
  cycloneDXComponentMember,
  cycloneDXComponentOverlay,
} from './cyclonedx-overlays.js'

import type { JsonValue } from '../util/canonical-json.js'
import type { CycloneDXComponentMember } from './cyclonedx-overlays.js'

export const CYCLONEDX_SPEC_VERSIONS: readonly string[] = ['1.5', '1.6', '1.7']

export type CycloneDXRule =
  | 'notCycloneDX'
  | 'specVersion'
  | 'malformed'
  | 'unknownMember'
  | 'noRootComponent'
  | 'noBomRef'
  | 'duplicateBomRef'
  | 'unknownRef'
  | 'serviceDependency'
  | 'duplicateDependency'
  | 'signedOrder'
  | 'sameProducer'
  | 'notRead'
  | 'unwritable'

export class CycloneDXError extends Error {
  constructor(
    readonly rule: CycloneDXRule,
    message: string,
  ) {
    super(message)
  }
}

function refuse(rule: CycloneDXRule, message: string): never {
  throw new CycloneDXError(rule, message)
}

export type CycloneDXJsonObject = { readonly [name: string]: JsonValue }

export type CycloneDXComponent = {
  readonly bomRef: string
  readonly members: ReadonlyMap<CycloneDXComponentMember, JsonValue>
  // The bom-ref of the component whose `components` lists it.
  readonly parent: string | undefined
}

export type CycloneDXDependency = {
  readonly dependsOn: readonly string[]
  readonly provides: readonly string[] | undefined
}

/**
 * The parts of a BOM the core holds, and `rest`: every other member, with
 * `metadata` but its `component`.
 */
export type CycloneDXBom = {
  readonly rest: CycloneDXJsonObject
  readonly root: string
  // The root first.
  readonly components: readonly CycloneDXComponent[]
  // By ref; a component with no entry has dependencies the BOM does not state.
  readonly dependencies: ReadonlyMap<string, CycloneDXDependency>
}

const BOM_MEMBERS = [
  '$schema',
  'bomFormat',
  'specVersion',
  'serialNumber',
  'version',
  'metadata',
  'components',
  'services',
  'externalReferences',
  'dependencies',
  'compositions',
  'vulnerabilities',
  'annotations',
  'formulation',
  'declarations',
  'definitions',
  'citations',
  'properties',
  'signature',
]

const COMPONENT_MEMBERS: readonly string[] = [
  ...CYCLONEDX_COMPONENT_MEMBERS.slice(0, 2),
  'bom-ref',
  ...CYCLONEDX_COMPONENT_MEMBERS.slice(2, 26),
  'components',
  ...CYCLONEDX_COMPONENT_MEMBERS.slice(26),
]

function isJsonObject(value: JsonValue | undefined): value is CycloneDXJsonObject {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function isJsonArray(value: JsonValue | undefined): value is readonly JsonValue[] {
  return Array.isArray(value)
}

function objectOf(value: JsonValue | undefined, where: string): CycloneDXJsonObject {
  return isJsonObject(value) ? value : refuse('malformed', `${where} is not an object`)
}

function arrayOf(value: JsonValue | undefined, where: string): readonly JsonValue[] {
  if (value === undefined) {
    return []
  }
  return isJsonArray(value) ? value : refuse('malformed', `${where} is not an array`)
}

function refOf(value: JsonValue | undefined, where: string): string {
  return typeof value === 'string' && value.length > 0
    ? value
    : refuse('malformed', `${where} is not a non-empty string`)
}

function refsOf(value: JsonValue | undefined, where: string): string[] {
  const refs = arrayOf(value, where).map((ref, at) => refOf(ref, `${where}[${at}]`))
  const seen = new Set<string>()
  for (const ref of refs) {
    if (seen.has(ref)) {
      refuse('malformed', `${where} lists ${ref} twice`)
    }
    seen.add(ref)
  }
  return refs
}

/** Checks what the core holds; every other member is kept as the BOM gives it. */
export function parseCycloneDX(json: unknown): CycloneDXBom {
  if (
    typeof json !== 'object' ||
    json === null ||
    Array.isArray(json) ||
    !('bomFormat' in json) ||
    json.bomFormat !== 'CycloneDX'
  ) {
    return refuse('notCycloneDX', 'The document is not a CycloneDX JSON BOM')
  }
  if (!isJsonValue(json) || !isJsonObject(json)) {
    return refuse('malformed', 'The BOM holds a value JSON cannot')
  }
  const bom = json
  const specVersion = bom['specVersion']
  if (typeof specVersion !== 'string' || !CYCLONEDX_SPEC_VERSIONS.includes(specVersion)) {
    return refuse('specVersion', `CycloneDX ${String(specVersion)} is not read`)
  }
  if (bom['signature'] !== undefined) {
    return refuse(
      'signedOrder',
      'The BOM is signed, and its signature covers the order of its components and dependencies',
    )
  }
  const metadata = bom['metadata']
  if (metadata === undefined) {
    return refuse('noRootComponent', 'The BOM has no metadata.component')
  }
  const metadataObject = objectOf(metadata, 'metadata')
  const root = metadataObject['component']
  if (root === undefined) {
    return refuse('noRootComponent', 'The BOM has no metadata.component')
  }

  const kinds = new Map<string, 'component' | 'service'>()
  const components: CycloneDXComponent[] = []
  const pending: { json: JsonValue; where: string; parent: string | undefined }[] = []
  const topLevel = arrayOf(bom['components'], 'components')
  for (let at = topLevel.length - 1; at >= 0; at--) {
    const json = topLevel[at]
    if (json !== undefined) {
      pending.push({ json, where: `components[${at}]`, parent: undefined })
    }
  }
  pending.push({ json: root, where: 'metadata.component', parent: undefined })
  for (let next = pending.pop(); next; next = pending.pop()) {
    const { component, nested } = parseComponent(next.json, next.where, next.parent)
    kinds.set(component.bomRef, 'component')
    components.push(component)
    for (let at = nested.length - 1; at >= 0; at--) {
      const json = nested[at]
      if (json !== undefined) {
        pending.push({ json, where: `${next.where}.components[${at}]`, parent: component.bomRef })
      }
    }
  }
  addServices(bom['services'], kinds)
  const holders = bomRefHolders(bom)
  for (const ref of kinds.keys()) {
    if ((holders.get(ref) ?? 0) > 1) {
      refuse('duplicateBomRef', `Bom-ref ${ref} names a ${kinds.get(ref)} and another object`)
    }
  }

  const dependencies = new Map<string, CycloneDXDependency>()
  const inGraph = (ref: string, where: string) => {
    const kind = kinds.get(ref)
    if (kind === 'service') {
      refuse('serviceDependency', `${where} names service ${ref}`)
    }
    if (kind === undefined) {
      refuse('unknownRef', `${where} names ${ref}, which no component of the BOM has`)
    }
    return ref
  }
  for (const [at, entry] of arrayOf(bom['dependencies'], 'dependencies').entries()) {
    const where = `dependencies[${at}]`
    const object = objectOf(entry, where)
    for (const name of Object.keys(object)) {
      if (name !== 'ref' && name !== 'dependsOn' && name !== 'provides') {
        refuse('unknownMember', `${where} has member ${name}`)
      }
    }
    const ref = inGraph(refOf(object['ref'], `${where}.ref`), `${where}.ref`)
    if (dependencies.has(ref)) {
      refuse('duplicateDependency', `${where} repeats the entry of ${ref}`)
    }
    const dependsOn = refsOf(object['dependsOn'], `${where}.dependsOn`).map(
      (target, index) => inGraph(target, `${where}.dependsOn[${index}]`),
    )
    const provides = object['provides']
    if (provides !== undefined && !CYCLONEDX_OVERLAYS['cyclonedx.provides'].isValue(provides)) {
      refuse('malformed', `${where}.provides is not a list of strings`)
    }
    dependencies.set(ref, { dependsOn, provides })
  }

  const rest = Object.fromEntries(
    Object.entries(bom).filter(([name]) => name !== 'components' && name !== 'dependencies'),
  )
  return {
    rest: {
      ...rest,
      metadata: Object.fromEntries(
        Object.entries(metadataObject).filter(([name]) => name !== 'component'),
      ),
    },
    root: components[0]?.bomRef ?? refuse('noRootComponent', 'The BOM has no metadata.component'),
    components,
    dependencies,
  }
}

// How many objects of the BOM have each bom-ref, wherever they are.
function bomRefHolders(bom: CycloneDXJsonObject): Map<string, number> {
  const holders = new Map<string, number>()
  const pending: JsonValue[] = [bom]
  for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
    if (isJsonArray(next)) {
      for (const element of next) {
        pending.push(element)
      }
    } else if (isJsonObject(next)) {
      const ref = next['bom-ref']
      if (typeof ref === 'string') {
        holders.set(ref, (holders.get(ref) ?? 0) + 1)
      }
      for (const member of Object.values(next)) {
        pending.push(member)
      }
    }
  }
  return holders
}

function parseComponent(
  json: JsonValue,
  where: string,
  parent: string | undefined,
): { component: CycloneDXComponent; nested: readonly JsonValue[] } {
  const object = objectOf(json, where)
  const bomRef = object['bom-ref']
  if (bomRef === undefined) {
    refuse('noBomRef', `${where} has no bom-ref, so the core cannot name it`)
  }
  const members = new Map<CycloneDXComponentMember, JsonValue>()
  for (const [name, value] of Object.entries(object)) {
    if (name === 'bom-ref' || name === 'components') {
      continue
    }
    const member = cycloneDXComponentMember(name)
    if (member === undefined) {
      return refuse('unknownMember', `${where} has member ${name}`)
    }
    if (!CYCLONEDX_OVERLAYS[cycloneDXComponentOverlay(member)].isValue(value)) {
      refuse('malformed', `${where}.${name} has a value the schema refuses`)
    }
    members.set(member, value)
  }
  if (members.has('signature') && object['components'] !== undefined) {
    refuse(
      'signedOrder',
      `${where} is signed, and its signature covers its components as the BOM lists them`,
    )
  }
  return {
    component: { bomRef: refOf(bomRef, `${where}.bom-ref`), members, parent },
    nested: arrayOf(object['components'], `${where}.components`),
  }
}

function addServices(
  json: JsonValue | undefined,
  kinds: Map<string, 'component' | 'service'>,
): void {
  const pending = arrayOf(json, 'services').map((service, at) => ({
    service,
    where: `services[${at}]`,
  }))
  for (let next = pending.pop(); next; next = pending.pop()) {
    const { service, where } = next
    const object = objectOf(service, where)
    const bomRef = object['bom-ref']
    if (bomRef !== undefined) {
      kinds.set(refOf(bomRef, `${where}.bom-ref`), 'service')
    }
    for (const [at, nested] of arrayOf(object['services'], `${where}.services`).entries()) {
      pending.push({ service: nested, where: `${where}.services[${at}]` })
    }
  }
}

/**
 * Writes `bom` as CycloneDX JSON: components and dependency entries by
 * bom-ref, members in the schema's order, and no empty `components`,
 * `dependencies` or `dependsOn`.
 */
export function cycloneDXJson(bom: CycloneDXBom): CycloneDXJsonObject {
  const children = new Map<string | undefined, CycloneDXComponent[]>()
  const byRef = new Map<string, CycloneDXComponent>()
  for (const component of bom.components) {
    byRef.set(component.bomRef, component)
    const listed = children.get(component.parent)
    if (listed) {
      listed.push(component)
    } else {
      children.set(component.parent, [component])
    }
  }
  for (const listed of children.values()) {
    listed.sort((a, b) => compareCodeUnits(a.bomRef, b.bomRef))
  }
  const written = new Map<string, CycloneDXJsonObject>()
  for (const component of nestedFirst(bom.components, byRef, children)) {
    const listed = (children.get(component.bomRef) ?? []).map(
      child =>
        written.get(child.bomRef) ??
        refuse('unwritable', `Component ${child.bomRef} is listed under itself`),
    )
    written.set(
      component.bomRef,
      inOrder(COMPONENT_MEMBERS, [
        ...component.members,
        ['bom-ref', component.bomRef],
        ...(listed.length ? [['components', listed] as const] : []),
      ]),
    )
  }
  const rootJson =
    written.get(bom.root) ?? refuse('unwritable', `The BOM has no root component ${bom.root}`)
  if (bom.components.find(({ bomRef }) => bomRef === bom.root)?.parent !== undefined) {
    refuse('unwritable', `Root component ${bom.root} is listed under another`)
  }
  const topLevel = (children.get(undefined) ?? [])
    .filter(({ bomRef }) => bomRef !== bom.root)
    .map(({ bomRef }) => written.get(bomRef) ?? refuse('unwritable', `No component ${bomRef}`))
  const kept = bom.rest['metadata'] ?? {}
  const metadata = isJsonObject(kept)
    ? kept
    : refuse('unwritable', 'The BOM keeps metadata that is not an object')
  const dependencies = [...bom.dependencies]
    .sort(([a], [b]) => compareCodeUnits(a, b))
    .map(([ref, { dependsOn, provides }]) =>
      Object.fromEntries([
        ['ref', ref],
        ...(dependsOn.length ? [['dependsOn', [...dependsOn].sort(compareCodeUnits)] as const] : []),
        ...(provides === undefined ? [] : [['provides', provides] as const]),
      ]),
    )
  return inOrder(BOM_MEMBERS, [
    ...Object.entries(bom.rest),
    ['metadata', { ...metadata, component: rootJson }],
    ...(topLevel.length ? [['components', topLevel] as const] : []),
    ...(dependencies.length ? [['dependencies', dependencies] as const] : []),
  ])
}

function nestedFirst(
  components: readonly CycloneDXComponent[],
  byRef: ReadonlyMap<string, CycloneDXComponent>,
  children: ReadonlyMap<string | undefined, readonly CycloneDXComponent[]>,
): CycloneDXComponent[] {
  const order: CycloneDXComponent[] = []
  const tops = children.get(undefined) ?? []
  const stack = tops.map(component => ({ component, expanded: false }))
  while (stack.length) {
    const top = stack.pop()
    if (!top) {
      break
    }
    if (top.expanded) {
      order.push(top.component)
      continue
    }
    stack.push({ component: top.component, expanded: true })
    for (const child of children.get(top.component.bomRef) ?? []) {
      stack.push({ component: child, expanded: false })
    }
  }
  if (order.length !== components.length) {
    const missing = components.find(({ parent }) => parent !== undefined && !byRef.has(parent))
    return refuse(
      'unwritable',
      missing
        ? `Component ${missing.bomRef} is listed under ${missing.parent}, which the BOM does not have`
        : 'A component is listed under itself',
    )
  }
  return order
}

function inOrder(
  order: readonly string[],
  members: readonly (readonly [string, JsonValue])[],
): CycloneDXJsonObject {
  const rank = (name: string) => {
    const at = order.indexOf(name)
    return at < 0 ? order.length : at
  }
  return Object.fromEntries(
    [...members].sort(([a], [b]) => rank(a) - rank(b) || compareCodeUnits(a, b)),
  )
}
