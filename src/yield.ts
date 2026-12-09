export type YieldHook = {
  shouldYield(): boolean
  yield(): Promise<void>
}

let hook: YieldHook = {
  shouldYield: () => false,
  yield: () => Promise.resolve(),
}

// Long walks call this so a host can keep its event loop turning; hosts that
// need it install their own scheduler once at startup.
export function setYieldHook(next: YieldHook): void {
  hook = next
}

export function shouldYieldEventLoop(): boolean {
  return hook.shouldYield()
}

export function yieldEventLoop(): Promise<void> {
  return hook.yield()
}
