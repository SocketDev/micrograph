/// Recursion as deep as its input, on a stack grown as it needs.
pub fn deeper<T>(step: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, step)
}
