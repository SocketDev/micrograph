# Interactive explorer

A local page where moving the mouse over a dependency graph asks the engine relational questions, each answered while the pointer is still there.

```sh
pnpm run build:native && pnpm run build && node examples/interactive/server.ts
```

Then open http://127.0.0.1:4949/. Node runs `server.ts` by stripping its types (Node 22.18 or later).

- With no file, it generates a synthetic monorepo of a few thousand packages, recorded through the lockfile encoder. `--seed` and `--scale` change it.
- `node examples/interactive/server.ts my.micrograph.json` explores a micrograph of your own. `--port` picks the port.
- No dependencies: Node's `http`, one HTML page, a canvas and SVG.

## What it asks

| Interaction | Query | Shows |
|---|---|---|
| hover a dot | `dependents(pkg, cross: all)` | every package that brings it in, per reading |
| hover a dot | `dependencies(pkg, cross: all)` | every package it brings in, per reading |
| hover a dot | `dropped(pkg, cross: all)` | of those, the packages that drop out without it: nothing else keeps them |
| click | `dependencies(pkg, cross: all)`, `dropped(pkg, cross: all)` | side by side: all it brings in, and what drops out without it |
| click | `why(pkg, k: 6, cross: all, total)` | the six shortest paths, drawn as one graph with a node per package, and the exact count of all |
| click | `count(paths(group, all, nodes(member), deps(pkg)))` | which members reach it, and by how many paths |
| click | `introducedBy(pkg, cross: all)` | the direct dependencies that bring it in, per group |
| click | uses of it within and outside groups with `example.development` | production or development groups |
| click | `dependents(pkg, depth: 1, cross: all)`, `explain(pkg, [], cross: all)` | direct dependents; the size of its whole why-graph |
| type | `nodes(package, id, *text*)` | glob search |
| start | `variants()`, development-only packages (query language §5's composition) | the dots' colours |

`pkg` is `named(package, id, param)`; `deps(pkg)` is `listers(pkg, dependency, subject)`. Each query is compiled once and run with the package's id as a param.

## The readout

- **Engine time:** the engine's own `stats.ms`, summed over the queries of the last hover, click or search.
- **Round trip:** the browser's fetch, which adds waiting in the server's one-at-a-time queue, shaping the answer, HTTP and JSON.
- **p50, p95:** engine time per interaction, over the recent ones.
- **Held, built:** the most one query of the interaction held (B5) against that query's memory limit, and the cache they built (B6).
- **Server RSS**, the document's raw and brotli sizes, and its node and edge counts.

Development groups are marked by a host overlay, `example.development` on `group`, never by a group's name (spec §7). A file without it gets no production or development split.
