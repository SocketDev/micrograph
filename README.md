# Socket μgraph

A spec language and engine for lightweight, information-rich graphs. A spec declares node kinds, edges, walks and overlays; the engine builds, composes, validates and queries graphs of any spec.

- **Micrograph** (μgraph): a graph's document, one flat JSON array; its header names the spec.
- **Macrograph**: the same graph expanded for reading; never parsed back.

Its SBOM spec is Rich SBOM.

## Rich SBOM

A spec for how software was resolved: which packages, through which dependencies, for which parts of a project, plus anything else a tool knows.

- **Minimal core:** packages, dependencies, dependency groups, members, workspaces, producers.
- **Overlays:** everything else, named and optional. Readers skip ones they don't know; hosts add their own.
- **Flat:** one JSON array; references are positions. Written as a stream.
- **Shared:** equal subtrees are one record.
- **Canonical:** one order and encoding, so equal graphs are equal bytes.
- **Composes by union:** commutative, associative, idempotent.
- **Host-chosen identity:** a package id is an opaque string.

Spec: [docs/rich-sbom.md](docs/rich-sbom.md); query language: [docs/query-language.md](docs/query-language.md). Examples: [examples/](examples), as micrographs and macrographs.

## Example

```ts
import { RichSBOMStore } from '@socketsecurity/micrograph/store'
import { RichSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { RICH_SBOM_OVERLAYS } from '@socketsecurity/micrograph/overlay-registry'

const store = new RichSBOMStore((id: string) => id)

const lodash = store.add({ kind: 'package', id: 'lodash@4.17.21' })
const usesLodash = store.add({ kind: 'dependency', package: lodash })
const main = store.add({ kind: 'dependencyGroup', name: 'main', direct: [usesLodash] })
const app = store.add({ kind: 'member', key: '.', dependencyGroups: [main] })
const workspace = store.add({ kind: 'workspace', root: app, members: [app] })
const producer = store.add({ kind: 'producer', tool: 'example', workspaces: [workspace] })

const overlays = new RichSBOMOverlays(store, RICH_SBOM_OVERLAYS)
overlays.set('definedAt', [producer, workspace, app], { file: 'package.json' })

for await (const chunk of overlays.chunks()) process.stdout.write(chunk)
```

writes:

```json
[{"spec":"rich-sbom","type":"header","version":1},{"id":"lodash@4.17.21","type":"package"},{"package":1,"type":"dependency"},{"direct":[2],"name":"main","type":"dependencyGroup"},{"dependencyGroups":[3],"key":".","type":"member"},{"members":[4],"root":4,"type":"workspace"},{"tool":"example","type":"producer","workspaces":[5]},{"at":[0],"entries":[[{"file":"package.json"}]],"name":"definedAt","scope":[6,5],"subjects":1,"type":"overlay"}]
```

- `RichSBOMOverlays.load` reads a document back.
- `validateRichSBOM` checks it against the spec.
- `richSBOMMacrograph` (`macrograph`) writes the macrograph; `macrographText` lays it out.

## Use

- Hosts use it as a git submodule and pnpm workspace package, `@socketsecurity/micrograph`.
- No runtime dependencies; imports nothing from its host. `setYieldHook` (`yield`) lets a host yield during long walks.
- Node 22.12+, so CommonJS hosts can `require()` it.

## Modules

Subpaths of `@socketsecurity/micrograph`.

- `graph-builder`: `GraphBuilder` builds, loads, composes and writes documents of any spec. `RichSBOMStore` is it over Rich SBOM.
- `graph-rebind`: `rebindGraphOverlays` carries overlays to a new document by the spec's `rebinding`.
- `graph-validate`: `validateGraph` checks a document against its spec.
- `graph-extensions`: `bindGraphExtensions` registers a host's code for checks a spec can't state (e.g. W13).
- `overlay`: `GraphOverlays` reads, checks and writes any spec's overlays.
- `graph-query`: one query language for every spec: subject sets, lifts, overlay filters, walks. Path counts are exact; listings fail past their budget.
  - A query returns its answer or why it failed (budget, time, memory, unsupported shape, error), plus unresolved nodes passed and cost. Never a partial answer.
- `cyclonedx-read`, `cyclonedx-write`, `cyclonedx-equivalence`: CycloneDX JSON in, out, and compared (spec §8).
- `sbom-projection`: a workspace as a flat SBOM, one record per package (spec §7).
- `cyclonedx-export`: a producer as CycloneDX BOMs: one read from CycloneDX as read, any other as 1.6 (spec §7, §8).
- `spdx-read`, `spdx-write`, `spdx-equivalence`: SPDX 2.3 JSON in, out, and compared (spec §8).
- `spdx-export`: a producer as SPDX documents: one read from SPDX as read, any other as 2.3 (spec §7, §8).

## Native engine

- Queries run in Rust. Cargo workspace in `crates/`: `micrograph` (engine), `micrograph-node` (Node addon).
- `loadGraphQueryNative` (`graph-query-native`) loads a build of the same version; `GraphQueryEngine` takes it and the document's bytes.
- An answer's subject sets and universes keep their engine alive; subjects list in their kind's order (spec §8).
- A subject set is rows per anchor and prefix, each a bitset over the ends listed there.
- Steps: a set operation costs one per row and bitset word; every loop over subjects, one per subject; a list the subject index builds, one per node and edge it reads.
- Releases tagged `native-v<version>`: Linux (glibc) and macOS, x64 and arm64, with SHA-256 sums.
- `pnpm run build:native` (needs Rust) builds `target/micrograph-native.node` for the tests; `MICROGRAPH_NATIVE=<path>` picks another.
- One query or listing per engine at a time on libuv's pool; raise `UV_THREADPOOL_SIZE` for many engines.
- `micrograph-bench`: a query's peak heap and each engine part's share. `cargo run --release -p micrograph-bench -- <spec> <document> <queries> <name>`; spec from `nativeSpec`, queries `[{ name, node }]`.

## Development

- `pnpm install`, `pnpm run build:native`, `pnpm run typecheck`, `pnpm test`.
- Specs: `src/format/rich-sbom-spec.json` plus one per overlay set; `pnpm run generate` rewrites the generated types.
