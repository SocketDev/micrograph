import { shouldYieldEventLoop, yieldEventLoop } from './yield.js'

const REFUSED = /[\p{Cs}\p{Noncharacter_Code_Point}]/u

function isNoncharacter(point: number): boolean {
  return (point >= 0xfdd0 && point <= 0xfdef) || (point & 0xfffe) === 0xfffe
}

/**
 * The first thing in a parsed JSON value that I-JSON (RFC 7493) refuses: a
 * lone surrogate or noncharacter (§2.1) or a number past binary64's range
 * (§2.2's SHOULD NOT, required here). A repeated member name (§2.3) is lost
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
  for (let visited = 1; pending.length > 0; visited++) {
    if (visited % 4096 === 0) {
      yield
    }
    const next = pending.pop()
    if (next === Infinity || next === -Infinity) {
      return "has a number beyond binary64's range"
    } else if (typeof next === 'string') {
      const broken = iJsonStringBreak(next)
      if (broken) {
        return broken
      }
    } else if (Array.isArray(next)) {
      for (let at = next.length - 1; at >= 0; at--) {
        pushMayBreak(pending, next[at])
      }
    } else if (typeof next === 'object' && next !== null) {
      const names = Object.keys(next)
      const members = Object.values(next)
      for (let at = names.length - 1; at >= 0; at--) {
        pushMayBreak(pending, members[at])
        pending.push(names[at])
      }
    }
  }
  return undefined
}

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
