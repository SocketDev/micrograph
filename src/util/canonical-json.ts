import { iJsonStringBreak } from './i-json.js'

// A member whose value is `undefined` is absent, as in JSON. Any other object
// is written by its own enumerable members, so a Map or a Set is `{}`, and
// anything else JSON cannot hold throws.
export function canonicalJson(value: unknown): string {
  return shallowJson(value, 0, () => undefined)
}

/** As `canonicalJson`, taking each container's text `known` gives. */
export function canonicalJsonKnowing(value: unknown, known: KnownTexts): string {
  return shallowJson(value, 0, known)
}

/** A container's canonical JSON where its caller already has it. */
export type KnownTexts = (container: object) => string | undefined

// Deeper nesting goes to an explicit stack, so any depth JSON.parse accepts
// fits.
export const RECURSION_DEPTH = 256

function shallowJson(value: unknown, depth: number, known: KnownTexts): string {
  const container = jsonContainer(value)
  if (!container) {
    return jsonScalar(value)
  }
  const text = known(container)
  if (text !== undefined) {
    return text
  }
  if (depth === RECURSION_DEPTH) {
    return deepJson(container, known)
  }
  if (Array.isArray(container)) {
    const elements: unknown[] = container
    return `[${Array.from(elements, element => {
      if (element === undefined) {
        throw new TypeError('An array element is undefined')
      }
      return shallowJson(element, depth + 1, known)
    }).join(',')}]`
  }
  const members: [string, unknown][] = Object.entries(container)
  return `{${members
    .filter(([, member]) => member !== undefined)
    .sort(([a], [b]) => compareCodeUnits(a, b))
    .map(
      ([key, member]) =>
        `${jsonString(key)}:${shallowJson(member, depth + 1, known)}`,
    )
    .join(',')}}`
}

function deepJson(root: object, known: KnownTexts): string {
  const stack: JsonFrame[] = []
  const onPath = new Set<object>()
  const open = (container: object, prefix: string) => {
    if (onPath.has(container)) {
      throw new TypeError('A JSON value contains itself')
    }
    onPath.add(container)
    stack.push(jsonFrame(container, prefix))
  }
  open(root, '')
  for (let frame = stack.at(-1); frame; frame = stack.at(-1)) {
    const index = frame.at++
    if (index === frame.values.length) {
      stack.pop()
      onPath.delete(frame.container)
      const text = frame.keys
        ? `{${frame.parts.join(',')}}`
        : `[${frame.parts.join(',')}]`
      const parent = stack.at(-1)
      if (!parent) {
        return text
      }
      parent.parts.push(frame.prefix + text)
      continue
    }
    const member = frame.values[index]
    if (member === undefined) {
      throw new TypeError('An array element is undefined')
    }
    const key = frame.keys?.[index]
    const prefix = key === undefined ? '' : `${jsonString(key)}:`
    const container = jsonContainer(member)
    const text = container && known(container)
    if (text !== undefined) {
      frame.parts.push(prefix + text)
    } else if (container) {
      open(container, prefix)
    } else {
      frame.parts.push(prefix + jsonScalar(member))
    }
  }
  throw new Error('No JSON value written')
}

type JsonFrame = {
  readonly container: object
  readonly keys: readonly string[] | undefined
  readonly values: readonly unknown[]
  readonly prefix: string
  readonly parts: string[]
  at: number
}

function jsonFrame(container: object, prefix: string): JsonFrame {
  if (Array.isArray(container)) {
    const values: unknown[] = container
    return { container, keys: undefined, values, prefix, parts: [], at: 0 }
  }
  const members: [string, unknown][] = Object.entries(container)
    .filter(([, member]) => member !== undefined)
    .sort(([a], [b]) => compareCodeUnits(a, b))
  return {
    container,
    keys: members.map(([key]) => key),
    values: members.map(([, member]) => member),
    prefix,
    parts: [],
    at: 0,
  }
}

function jsonContainer(value: unknown): object | undefined {
  return typeof value === 'object' && value !== null ? value : undefined
}

function jsonScalar(value: unknown): string {
  if (value === null) {
    return 'null'
  }
  switch (typeof value) {
    case 'boolean':
      return value ? 'true' : 'false'
    case 'number':
      if (!Number.isFinite(value)) {
        throw new TypeError(`${value} is not a JSON number`)
      }
      return JSON.stringify(value)
    case 'string':
      return jsonString(value)
    default:
      throw new TypeError(`A ${typeof value} is not JSON`)
  }
}

/** Each member's value is already canonical JSON; `undefined` is absent. */
export function canonicalJsonOfTexts(
  members: Readonly<Record<string, string | undefined>>,
): string {
  const present: [string, string][] = []
  for (const [key, text] of Object.entries(members)) {
    if (text !== undefined) {
      present.push([key, text])
    }
  }
  present.sort(([a], [b]) => compareCodeUnits(a, b))
  const written = present.map(([key, text]) => `${jsonString(key)}:${text}`)
  return `{${written.join(',')}}`
}

// Writers write only what readers take: I-JSON (RFC 7493 §2.1).
export function refuseNonIJsonString(text: string): void {
  const broken = iJsonStringBreak(text)
  if (broken) {
    throw new TypeError(`A string that ${broken} is not I-JSON`)
  }
}

export function jsonString(text: string): string {
  refuseNonIJsonString(text)
  return JSON.stringify(text)
}

export function compareCodeUnits(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0
}

export type JsonValue =
  | null
  | boolean
  | number
  | string
  | readonly JsonValue[]
  | { readonly [name: string]: JsonValue }

export function isJsonObject(
  value: JsonValue | undefined,
): value is { readonly [name: string]: JsonValue } {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** A value JSON.parse could give: plain objects and arrays, finite numbers. */
export function isJsonValue(value: unknown): value is JsonValue {
  const onPath = new Set<object>()
  const stack: { container: object; members: readonly unknown[]; at: number }[] = []
  let next: unknown = value
  for (;;) {
    if (typeof next === 'number' && !Number.isFinite(next)) {
      return false
    }
    if (!isJsonScalar(next)) {
      const members = jsonMembers(next)
      if (!members || typeof next !== 'object' || next === null || onPath.has(next)) {
        return false
      }
      onPath.add(next)
      stack.push({ container: next, members, at: 0 })
    }
    let frame = stack.at(-1)
    while (frame && frame.at === frame.members.length) {
      onPath.delete(frame.container)
      stack.pop()
      frame = stack.at(-1)
    }
    if (!frame) {
      return true
    }
    next = frame.members[frame.at++]
  }
}

function isJsonScalar(value: unknown): boolean {
  return (
    value === null ||
    typeof value === 'string' ||
    typeof value === 'boolean' ||
    typeof value === 'number'
  )
}

function jsonMembers(value: unknown): readonly unknown[] | undefined {
  if (Array.isArray(value)) {
    const elements: readonly unknown[] = value
    for (let at = 0; at < elements.length; at++) {
      if (!(at in elements)) {
        return undefined
      }
    }
    return elements
  }
  if (typeof value !== 'object' || value === null) {
    return undefined
  }
  const prototype: unknown = Object.getPrototypeOf(value)
  return prototype === Object.prototype || prototype === null
    ? Object.values(value)
    : undefined
}
