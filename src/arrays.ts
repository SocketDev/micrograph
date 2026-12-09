export function arrayUniq<T>(arr: readonly T[] | undefined): T[] {
  return Array.from(new Set(arr))
}

export function sortedUniq(values: Iterable<number>): number[] {
  const sorted = Array.from(values).sort((a, b) => a - b)
  return sorted.filter((value, at) => at === 0 || value !== sorted[at - 1])
}
