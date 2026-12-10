export type YieldHook = {
  shouldYield(): boolean
  yield(): Promise<void>
}

let hook: YieldHook = {
  shouldYield: () => false,
  yield: () => Promise.resolve(),
}

// Lets a host keep its event loop turning during long walks.
export function setYieldHook(next: YieldHook): void {
  hook = next
}

export function shouldYieldEventLoop(): boolean {
  return hook.shouldYield()
}

export function yieldEventLoop(): Promise<void> {
  return hook.yield()
}
