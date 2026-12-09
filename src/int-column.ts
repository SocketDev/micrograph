export class IntColumn {
  private data = new Int32Array(16)
  length = 0

  push(value: number): number {
    if (this.length === this.data.length) {
      const grown = new Int32Array(this.data.length * 2)
      grown.set(this.data)
      this.data = grown
    }
    this.data[this.length] = value
    return this.length++
  }

  view(from: number, to: number): Int32Array {
    if (from < 0 || to > this.length || from > to) {
      throw new Error(`No entries ${from} to ${to}`)
    }
    return this.data.subarray(from, to)
  }

  get values(): Int32Array {
    return this.data
  }

  at(index: number): number {
    const value = this.data[index]
    if (value === undefined || index >= this.length) {
      throw new Error(`No entry ${index}`)
    }
    return value
  }

  set(index: number, value: number): void {
    if (index < 0 || index >= this.length) {
      throw new Error(`No entry ${index}`)
    }
    this.data[index] = value
  }

  truncate(length: number): void {
    if (length < 0 || length > this.length) {
      throw new Error(`No entries to ${length}`)
    }
    this.length = length
  }
}
