// A member whose value is `undefined` is absent, as in JSON. Any other object
// is written by its own enumerable members, so a Map or a Set is `{}`, and
// anything else JSON cannot hold throws.
export function canonicalJson(value: unknown): string {
  return shallowJson(value, 0)
}

// Deeper nesting goes to an explicit stack, so any depth JSON.parse accepts
// fits.
export const RECURSION_DEPTH = 256

function shallowJson(value: unknown, depth: number): string {
  const container = jsonContainer(value)
  if (!container) {
    return jsonScalar(value)
  }
  if (depth === RECURSION_DEPTH) {
    return deepJson(container)
  }
  if (Array.isArray(container)) {
    const elements: unknown[] = container
    return `[${Array.from(elements, element => {
      if (element === undefined) {
        throw new TypeError('An array element is undefined')
      }
      return shallowJson(element, depth + 1)
    }).join(',')}]`
  }
  const members: [string, unknown][] = Object.entries(container)
  return `{${members
    .filter(([, member]) => member !== undefined)
    .sort(([a], [b]) => compareCodeUnits(a, b))
    .map(
      ([key, member]) =>
        `${JSON.stringify(key)}:${shallowJson(member, depth + 1)}`,
    )
    .join(',')}}`
}

function deepJson(root: object): string {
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
    const prefix = key === undefined ? '' : `${JSON.stringify(key)}:`
    const container = jsonContainer(member)
    if (container) {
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
      return JSON.stringify(value)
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
  const written = present.map(([key, text]) => `${JSON.stringify(key)}:${text}`)
  return `{${written.join(',')}}`
}

export function compareCodeUnits(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0
}
