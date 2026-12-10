# Socket μgraph

Micrograph (μgraph) is a spec language, engine and document format for lightweight, information-rich graphs. A spec declares a graph's node kinds, edges, walks and overlays; μgraph builds, composes, validates and queries documents of any spec, the same way for each.

Its SBOM spec is Rich SBOM.

## Rich SBOM

A minimal, lightweight format for recording how software was resolved: which packages a build used, through which dependencies, for which parts of a project. It also captures everything else a tool knows about them.

- **Minimal core.** Packages, dependencies, dependency groups, members, workspaces and the producers that recorded them. Nothing more is required to read a graph.
- **Rich by extension.** Everything else is an overlay: where a dependency is declared, the scope it was resolved in, the toolchain that ran, any fact a tool wants to attach. Overlays are named and optional. A reader takes the ones it knows and skips the rest, and a host defines its own without changing the core.
- **One flat array.** A document is a JSON array of records, and every reference is a position in it. There are no ids to repeat and no nesting to walk, and a document is written as a stream of pieces.
- **Stored once.** Equal subtrees are one record. A difference deep in one dependency group is stated once, not copied into every dependency above it.
- **Same graph, same bytes.** Records have one order and one encoding, so documents can be compared, cached and deduplicated byte for byte.
- **Composes by union.** Merging documents from several tools or runs is commutative, associative and idempotent: the order doesn't matter, and merging twice changes nothing.
- **Host-chosen identity.** A package is an opaque string the host picks. The format only compares these strings.

The format is specified in [docs/rich-sbom.md](docs/rich-sbom.md).

[examples/](examples) shows each idea of the format in a small document, in both the compact and the inlined form.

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
[{"format":"rich-sbom","type":"header","version":1},{"id":"lodash@4.17.21","type":"package"},{"package":1,"type":"dependency"},{"direct":[2],"name":"main","type":"dependencyGroup"},{"dependencyGroups":[3],"key":".","type":"member"},{"members":[4],"root":4,"type":"workspace"},{"tool":"example","type":"producer","workspaces":[5]},{"at":[0],"entries":[[{"file":"package.json"}]],"name":"definedAt","scope":[6,5],"subjects":1,"type":"overlay"}]
```

`RichSBOMOverlays.load` reads a document back, and `validateRichSBOM` checks one against the spec's rules. `inlineRichSBOM` (`@socketsecurity/micrograph/inlined`) writes an overlay set in the inlined form, a larger view for people to read that no reader parses back.

## Use

- Hosts check this repository out as a git submodule and use it as a pnpm workspace package, `@socketsecurity/micrograph`.
- No runtime dependencies. Modules import nothing from their host. A host that needs to keep its event loop turning during long walks calls `setYieldHook` once at startup.

## Development

- `pnpm install`, then `pnpm run typecheck` and `pnpm test`.
- The graph and its overlays are declared in `src/format/rich-sbom-spec.json` and one spec file per overlay set; `pnpm run generate` rewrites the types generated from them.
- `addCycloneDX` (`@socketsecurity/micrograph/cyclonedx-read`) reads a CycloneDX JSON BOM into a store as one producer, and `writeCycloneDX` (`cyclonedx-write`) writes it back; `cycloneDXDifference` (`cyclonedx-equivalence`) says where two BOMs differ, or that they are equivalent (spec §8).
- The engine reads any spec in the same grammar: `validateGraph` checks a document against a spec's own rules and extensions.
- `GraphBuilder` (`@socketsecurity/micrograph/graph-builder`) builds, loads, composes and writes documents of any spec; `RichSBOMStore` is it over Rich SBOM's spec. A spec with no `numbering` keeps every block in rank order. `rebindGraphOverlays` (`@socketsecurity/micrograph/graph-rebind`) rebinds overlays across a cut by a spec's `rebinding`.
- Queries run over a spec's declared walks: a walk may declare a crossing, where it continues from the walk sources another node lists, and the flag of nodes whose steps are unknown. Path counts are exact; listings and searches past their budget fail.
- Overlays of any spec are read, held and written by one layer: `GraphDocumentStore` reads a document's graph records for `GraphOverlays`, which checks each overlay against its declaration. A spec's overlay set declares each overlay's subject kind and value type.
- One query language serves every spec: node and subject sets of the spec's own kinds, lifts and lowerings its subject levels imply, filters by any overlay a host holds, and the walk queries above. A host may name overlays whose subjects it could not resolve: a walk node that is one, or names one, is unresolved too. Answers name the unresolved nodes their search passed.
- A run returns its answer or why it failed (past its step budget, time limit or memory limit, a shape the spec cannot answer, a query error), with the unresolved nodes passed and the time, steps and memory it took. It fails whole, never with part of an answer.
- Memory counts the values in the cache entries a run builds, other than the subject index's tree lists. An entry the run cannot hold is dropped, so a retry builds it again.
- A check a spec cannot state in its own terms, such as W13's lockfile form, is an extension: the spec names it with its parameters, and the host registers its code with `bindGraphExtensions`. A spec naming an extension no host registered is refused.
- The repository is also a Cargo workspace, its crates in `crates/`: `micrograph`, the query engine as a Rust library, and `micrograph-node`, a Node addon over it that runs the engine over a document's bytes. A host loads a build with `loadGraphQueryNative` (`@socketsecurity/micrograph/graph-query-native`), which refuses another version, and runs queries through `GraphQueryNativeEngine`; answers, unresolved nodes, steps, memory and failures are the TypeScript engine's. Releases tagged `native-v<version>` carry builds for Linux (glibc) and macOS, x64 and arm64, with SHA-256 sums. To build one: `cargo build --release` at the root, then copy `micrograph-node`'s library to a `.node` file. `MICROGRAPH_NATIVE=<path to it> pnpm test` checks it against the TypeScript engine. An engine runs one query at a time, on libuv's thread pool, so a host running many engines at once raises `UV_THREADPOOL_SIZE`.
- Requires Node 22.12 or later, so CommonJS hosts can `require()` the ES modules.
