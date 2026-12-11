# A workspace with a module dependency

Members `app` and `lib` are resolved together. `app` depends on `lib` as a module, and on beta; `lib` uses alpha.

- `app`'s dependency on `lib` (dependency 0) is a module dependency: it has a `member` edge instead of a `package` edge. It names member 1, in the member block, which follows the dependency block: the one edge to a later block.
- What the module brings in is `lib`'s own groups, so its dependency record lists no `dependsOn`.
- `lib` is also published, so it has a `package` edge to its own package (2).
- In the macrograph the module dependency names its member by key: `{ "member": "lib" }`.
