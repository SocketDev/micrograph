import { shouldYieldEventLoop, yieldEventLoop } from './yield.js'

const REFUSED = /[\p{Cs}\p{Noncharacter_Code_Point}]/u

/** The deepest a document nests: each array or object one deeper than what holds it, the outermost at 1 (§3). */
export const GRAPH_MAX_DEPTH = 64

function isNoncharacter(point: number): boolean {
  return (point >= 0xfdd0 && point <= 0xfdef) || (point & 0xfffe) === 0xfffe
}

/**
 * The first thing in a value that JSON cannot hold or I-JSON (RFC 7493)
 * refuses: a lone surrogate or noncharacter (§2.1) or a number past
 * binary64's range (§2.2's SHOULD NOT, required here); or nesting past
 * `GRAPH_MAX_DEPTH`, as a cycle does. A repeated member name (§2.3) is lost
 * to parsing.
 */
export async function iJsonBreak(value: unknown): Promise<string | undefined> {
  const steps = breakSteps(value)
  for (let step = steps.next(); ; step = steps.next()) {
    if (step.done) {
      return step.value
    }
    if (shouldYieldEventLoop()) {
      await yieldEventLoop()
    }
  }
}

/** As `iJsonBreak`, without yielding. */
export function iJsonBreakNow(value: unknown): string | undefined {
  const steps = breakSteps(value)
  let step = steps.next()
  while (!step.done) {
    step = steps.next()
  }
  return step.value
}

// Pauses every few thousand values, where a caller may yield.
function* breakSteps(value: unknown): Generator<void, string | undefined> {
  const pending: unknown[] = [value]
  let depth = 0
  for (let visited = 1; pending.length > 0; visited++) {
    if (visited % 4096 === 0) {
      yield
    }
    const next = pending.pop()
    if (next === CLOSED) {
      depth--
    } else if (typeof next === 'string') {
      const broken = iJsonStringBreak(next)
      if (broken) {
        return broken
      }
    } else if (isPlainArray(next)) {
      if (++depth > GRAPH_MAX_DEPTH) {
        return DEEP
      }
      pending.push(CLOSED)
      // A hole reads as undefined; queuing stops at the first, so a vast sparse array is refused at once.
      let end = 0
      while (end < next.length && next[end] !== undefined) {
        end++
      }
      for (let at = Math.min(end, next.length - 1); at >= 0; at--) {
        pushMayBreak(pending, next[at])
      }
    } else if (typeof next === 'object' && next !== null) {
      const names = plainKeys(next)
      if (names === undefined) {
        return CANNOT
      }
      if (++depth > GRAPH_MAX_DEPTH) {
        return DEEP
      }
      pending.push(CLOSED)
      for (const name of names.reverse()) {
        pushMayBreak(pending, Reflect.get(next, name))
        pending.push(name)
      }
    } else if (next === Infinity || next === -Infinity) {
      return "has a number beyond binary64's range"
    } else if (!needsNoCheck(next)) {
      return CANNOT
    }
  }
  return undefined
}

const DEEP = `nests deeper than ${GRAPH_MAX_DEPTH}`
const CANNOT = 'has a value JSON cannot hold'

// Marks where a container's members end on the walk's stack.
const CLOSED = Symbol('closed')

function pushMayBreak(pending: unknown[], value: unknown): void {
  if (!needsNoCheck(value)) {
    pending.push(value)
  }
}

function needsNoCheck(value: unknown): boolean {
  return value === null || typeof value === 'boolean' || Number.isFinite(value)
}

/** An array with no `toJSON` and no symbol key; its walkers check its holes. */
export function isPlainArray(value: unknown): value is unknown[] {
  return Array.isArray(value) && !hasToJSON(value) && Object.getOwnPropertySymbols(value).length === 0
}

function hasToJSON(value: object): boolean {
  return 'toJSON' in value && typeof value.toJSON === 'function'
}

/** An object JSON writes by its own members alone, nothing dropped. */
export function isPlainObject(value: unknown): value is object {
  return typeof value === 'object' && value !== null && plainKeys(value) !== undefined
}

/** A plain object's member names, in the order JSON writes them. */
function plainKeys(value: object): string[] | undefined {
  if (Array.isArray(value) || hasToJSON(value) || !isBareRoot(Object.getPrototypeOf(value))) {
    return undefined
  }
  const keys = Reflect.ownKeys(value)
  return keys.every((key): key is string => typeof key === 'string' && Object.prototype.propertyIsEnumerable.call(value, key))
    ? keys
    : undefined
}

// A root lending no enumerable member; another realm's Object.prototype is not this one's, so none is singled out.
function isBareRoot(prototype: unknown): boolean {
  if (prototype === null) {
    return true
  }
  if (typeof prototype !== 'object' || Object.getPrototypeOf(prototype) !== null) {
    return false
  }
  for (const _name in prototype) {
    return false
  }
  return true
}

/** Whether arrays and objects in `value` nest more than `limit` deep: a cycle does. */
export function nestsDeeperThan(value: unknown, limit: number): boolean {
  const pending = [value]
  const depths = [1]
  for (let depth = depths.pop(); depth !== undefined; depth = depths.pop()) {
    const next = pending.pop()
    if (typeof next !== 'object' || next === null) {
      continue
    }
    if (depth > limit) {
      return true
    }
    for (const member of Object.values(next)) {
      if (typeof member === 'object' && member !== null) {
        pending.push(member)
        depths.push(depth + 1)
      }
    }
  }
  return false
}

export function iJsonStringBreak(text: string): string | undefined {
  const [found] = REFUSED.exec(text) ?? []
  if (found === undefined) {
    return undefined
  }
  const point = found.codePointAt(0) ?? 0
  return isNoncharacter(point)
    ? `has noncharacter U+${point.toString(16).toUpperCase().padStart(4, '0')}`
    : 'has a lone surrogate'
}
