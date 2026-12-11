export function isNoncharacter(point: number): boolean {
  return (point >= 0xfdd0 && point <= 0xfdef) || (point & 0xfffe) === 0xfffe
}

/**
 * The first thing in a parsed JSON value that I-JSON (RFC 7493) refuses, in
 * the order JSON.parse built it: a lone surrogate or noncharacter (§2.1) or a
 * number past binary64's range (§2.2). A repeated member name (§2.3) is lost
 * to parsing.
 */
export function iJsonBreak(value: unknown): string | undefined {
  const pending: unknown[] = [value]
  while (pending.length > 0) {
    const next = pending.pop()
    if (next === Infinity || next === -Infinity) {
      return "has a number beyond binary64's range"
    } else if (typeof next === 'string') {
      const broken = stringBreak(next)
      if (broken) {
        return broken
      }
    } else if (Array.isArray(next)) {
      for (let at = next.length - 1; at >= 0; at--) {
        pending.push(next[at])
      }
    } else if (typeof next === 'object' && next !== null) {
      const names = Object.keys(next)
      const members = Object.values(next)
      for (let at = names.length - 1; at >= 0; at--) {
        pending.push(members[at], names[at])
      }
    }
  }
  return undefined
}

function stringBreak(text: string): string | undefined {
  for (let at = 0; at < text.length; at++) {
    const point = text.codePointAt(at) ?? 0
    if (point >= 0xd800 && point <= 0xdfff) {
      return 'has a lone surrogate'
    }
    if (point > 0xffff) {
      at++
    }
    if (isNoncharacter(point)) {
      return `has noncharacter U+${point.toString(16).toUpperCase().padStart(4, '0')}`
    }
  }
  return undefined
}
