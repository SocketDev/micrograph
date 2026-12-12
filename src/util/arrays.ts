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

/** Each list's start in the lists laid end to end, and one past the last. */
export function listStarts(lists: readonly (readonly number[])[]): Uint32Array {
  const starts = new Uint32Array(lists.length + 1)
  for (const [at, list] of lists.entries()) {
    starts[at + 1] = (starts[at] ?? 0) + list.length
  }
  return starts
}

export function flatLists(lists: readonly (readonly number[])[], starts = listStarts(lists)): Uint32Array {
  const values = new Uint32Array(starts[lists.length] ?? 0)
  for (const [at, list] of lists.entries()) {
    values.set(list, starts[at])
  }
  return values
}

export function splitLists(starts: Uint32Array, values: Int32Array | Uint32Array): number[][] {
  return Array.from({ length: starts.length - 1 }, (_, at) => Array.from(values.subarray(starts[at], starts[at + 1])))
}
