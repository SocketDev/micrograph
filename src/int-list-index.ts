// What makes two ids equal is the caller's.
export class IdTable {
  private ids = new Int32Array(1 << 10).fill(-1)
  private hashes = new Int32Array(1 << 10)
  private count = 0

  find(hash: number, matches: (id: number) => boolean): number | undefined {
    const mask = this.ids.length - 1
    for (let slot = hash & mask; ; slot = (slot + 1) & mask) {
      const id = this.ids[slot] ?? -1
      if (id < 0) {
        return undefined
      }
      if (this.hashes[slot] === (hash | 0) && matches(id)) {
        return id
      }
    }
  }

  insert(id: number, hash: number): void {
    if ((this.count + 1) * 2 > this.ids.length) {
      const { ids, hashes } = this
      this.ids = new Int32Array(ids.length * 2).fill(-1)
      this.hashes = new Int32Array(ids.length * 2)
      this.count = 0
      for (const [slot, entry] of ids.entries()) {
        if (entry >= 0) {
          this.place(entry, hashes[slot] ?? 0)
        }
      }
    }
    this.place(id, hash)
  }

  private place(id: number, hash: number): void {
    const mask = this.ids.length - 1
    let slot = hash & mask
    while ((this.ids[slot] ?? -1) >= 0) {
      slot = (slot + 1) & mask
    }
    this.ids[slot] = id
    this.hashes[slot] = hash
    this.count++
  }
}

export function hashInts(list: ArrayLike<number>): number {
  let h = 0x811c9dc5
  for (let at = 0; at < list.length; at++) {
    h = Math.imul(h ^ (list[at] ?? 0), 0x01000193)
  }
  return h >>> 0
}

export function equalInts(a: ArrayLike<number>, b: ArrayLike<number>): boolean {
  if (a.length !== b.length) {
    return false
  }
  for (let at = 0; at < a.length; at++) {
    if (a[at] !== b[at]) {
      return false
    }
  }
  return true
}

export class IntListIndex {
  private pool = new Int32Array(1 << 12)
  private used = 0
  private readonly starts: number[] = []
  private readonly ends: number[] = []
  private readonly table = new IdTable()

  get size(): number {
    return this.ends.length
  }

  at(id: number): Int32Array {
    const start = this.starts[id]
    const end = this.ends[id]
    if (start === undefined || end === undefined) {
      throw new Error(`No list ${id}`)
    }
    return this.pool.subarray(start, end)
  }

  intern(list: Int32Array): number {
    const hash = hashInts(list)
    const found = this.table.find(hash, id => equalInts(this.at(id), list))
    if (found !== undefined) {
      return found
    }
    const added = this.add(list)
    this.table.insert(added, hash)
    return added
  }

  // Numbered apart from any alike list: intern never finds it.
  add(list: Int32Array): number {
    this.starts.push(this.write(list))
    this.ends.push(this.used)
    return this.ends.length - 1
  }

  replace(id: number, list: Int32Array): void {
    this.starts[id] = this.write(list)
    this.ends[id] = this.used
  }

  private write(list: Int32Array): number {
    if (this.used + list.length > this.pool.length) {
      const pool = new Int32Array(
        Math.max(this.pool.length * 2, this.used + list.length),
      )
      pool.set(this.pool.subarray(0, this.used))
      this.pool = pool
    }
    const start = this.used
    this.pool.set(list, start)
    this.used += list.length
    return start
  }
}
