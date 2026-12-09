# A workspace with a module dependency

Members `app` and `lib` are resolved together. `app` depends on `lib` as a module, and on beta; `lib` uses alpha.

- `app`'s dependency on `lib` (4) is a module dependency: it has a `member` edge instead of a `package` edge. It points forward, at member 10, an exception to references pointing back.
- What the module brings in is `lib`'s own groups, so its dependency record lists no `dependsOn`.
- `lib` is also published, so it has a `package` edge to its own package (3).
- In the inlined form the module dependency names its member by key: `{ "member": "lib" }`.
