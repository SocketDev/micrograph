export function arrayUniq<T>(arr: readonly T[] | undefined): T[] {
  return Array.from(new Set(arr))
}

/**
 * The last index of ascending `sorted` whose value is at most `value`, or -1.
 * `hint`, the previous answer, makes calls in ascending order constant time.
 */
export function lastAtMost(
  sorted: Float64Array,
  value: number,
  hint = -1,
): number {
  if (
    hint >= 0 &&
    (sorted[hint] ?? Infinity) <= value &&
    (sorted[hint + 1] ?? Infinity) > value
  ) {
    return hint
  }
  const next = hint + 1
  if (
    next >= 0 &&
    (sorted[next] ?? Infinity) <= value &&
    (sorted[next + 1] ?? Infinity) > value
  ) {
    return next
  }
  let low = -1
  let high = sorted.length - 1
  while (low < high) {
    const middle = (low + high + 1) >>> 1
    if ((sorted[middle] ?? Infinity) <= value) {
      low = middle
    } else {
      high = middle - 1
    }
  }
  return low
}

export function sortedUniq(values: Iterable<number>): number[] {
  const sorted = Array.from(values).sort((a, b) => a - b)
  return sorted.filter((value, at) => at === 0 || value !== sorted[at - 1])
}
