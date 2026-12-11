# Corpus

Language-neutral cases, read by the TypeScript and Rust tests alike.

- `format/spec.jsonl`: one case per line: `name`, `base` (a spec file from the repository's root), `edits` applied in turn (`path` and `value`, or `path` and `delete`; a member set anew goes last, and a final `-` appends to a list), and `expected`: `{compiled}`, the spec as `NativeSpec.compiled` describes it (path tries flat, in preorder, each step with its `depth`), or `{refused}`, the error's message. Read by `src/graph/graph-spec-corpus.vitest.ts` (`--update` rewrites it) and `crates/micrograph/src/spec/tests.rs`.
