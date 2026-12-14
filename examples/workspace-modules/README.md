# A workspace with a module dependency

Members `app` and `lib` are resolved together. `app` depends on `lib` as a module, and on beta; `lib` uses alpha.

- `app`'s dependency on `lib` (dependency 1) is a module dependency: it has a `member` edge instead of a `package` edge. It names member 1, in the member block, which follows the dependency block: the one edge to a later block.
- What the module brings into `app` is its `dependsOn`, alpha (dependency 0): the `member` edge says only which member it is.
- `lib` is also published, so it has a `package` edge to its own package (2).
- In the readable form the module dependency names its member by key: `{ "member": "lib", "dependsOn": [0] }`.
