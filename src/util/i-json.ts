import { shouldYieldEventLoop, yieldEventLoop } from './yield.js'

const REFUSED = /[\p{Cs}\p{Noncharacter_Code_Point}]/u

/** The deepest a document nests: each array or object one deeper than what holds it, the outermost at 1 (§3). */
export const GRAPH_MAX_DEPTH = 64

function isNoncharacter(point: number): boolean {
  return (point >= 0xfdd0 && point <= 0xfdef) || (point & 0xfffe) === 0xfffe
}

/**
 * The first thing in a parsed JSON value that I-JSON (RFC 7493) refuses: a
 * lone surrogate or noncharacter (§2.1) or a number past binary64's range
 * (§2.2's SHOULD NOT, required here); or nesting past `GRAPH_MAX_DEPTH`. A
 * repeated member name (§2.3) is lost to parsing.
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
    } else if (next === Infinity || next === -Infinity) {
      return "has a number beyond binary64's range"
    } else if (typeof next === 'string') {
      const broken = iJsonStringBreak(next)
      if (broken) {
        return broken
      }
    } else if (typeof next === 'object' && next !== null) {
      if (++depth > GRAPH_MAX_DEPTH) {
        return `nests deeper than ${GRAPH_MAX_DEPTH}`
      }
      pending.push(CLOSED)
      if (Array.isArray(next)) {
        for (let at = next.length - 1; at >= 0; at--) {
          pushMayBreak(pending, next[at])
        }
      } else {
        const names = Object.keys(next)
        const members = Object.values(next)
        for (let at = names.length - 1; at >= 0; at--) {
          pushMayBreak(pending, members[at])
          pending.push(names[at])
        }
      }
    }
  }
  return undefined
}

// Marks where a container's members end on the walk's stack.
const CLOSED = Symbol('closed')

function pushMayBreak(pending: unknown[], value: unknown): void {
  if (
    typeof value === 'string' ||
    typeof value === 'object' ||
    value === Infinity ||
    value === -Infinity
  ) {
    pending.push(value)
  }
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
