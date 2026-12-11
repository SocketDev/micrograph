<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/banner-dark.svg">
    <img src="docs/banner-light.svg" alt="μgraph" width="580">
  </picture>
</p>

A spec language and engine for graphs. A spec declares node kinds, edges, walks and overlays; the engine builds, composes, validates and queries graphs of any spec.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/mascot/minimal-dark.svg"><img align="left" src="docs/mascot/minimal-light.svg" alt="Mu beside Mu reduced to eight nodes and seven edges" height="120" hspace="16"></picture>

<h3>Minimal</h3>
<ul>
  <li>A spec declares node kinds and edges</li>
  <li>Everything else is a named, optional overlay</li>
  <li>Readers skip overlays they don't know</li>
</ul>
<br clear="left">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/mascot/composable-dark.svg"><img align="left" src="docs/mascot/composable-light.svg" alt="One giraffe body shared by two different necks and heads" height="120" hspace="16"></picture>

<h3>Composable</h3>
<ul>
  <li>Graphs merge by union, in any order, any number of times</li>
  <li>Equal parts are stored once</li>
  <li>Equal graphs are equal bytes</li>
</ul>
<br clear="left">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/mascot/lightweight-dark.svg"><img align="left" src="docs/mascot/lightweight-light.svg" alt="Mu dangling below a pink balloon" height="120" hspace="16"></picture>

<h3>Lightweight</h3>
<ul>
  <li>Micrograph: one flat JSON array, references as positions</li>
  <li>Strings and subtrees written once</li>
  <li>Macrograph: the same graph expanded for reading</li>
</ul>
<br clear="left">

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/mascot/fast-dark.svg"><img align="left" src="docs/mascot/fast-light.svg" alt="Mu galloping along a graph path that lights up behind it" height="120" hspace="16"></picture>

<h3>Fast</h3>
<ul>
  <li>Native Rust engine over hybrid bitsets</li>
  <li>Answers stream</li>
  <li>Every query runs within a memory budget</li>
</ul>
<br clear="left">

Query language: [docs/query-language.md](docs/query-language.md).

## Example: MicroSBOM

[MicroSBOM](docs/micro-sbom.md) is a spec for how software was resolved: packages, dependencies, dependency groups, members, workspaces and producers, plus anything else a tool knows as overlays. A package id is an opaque string the host chooses. More in [examples/](examples), as micrographs and macrographs.

```ts
import { MicroSBOMStore } from '@socketsecurity/micrograph/store'
import { MicroSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { MICRO_SBOM_OVERLAYS } from '@socketsecurity/micrograph/overlay-registry'
import { exportMicroSBOM } from '@socketsecurity/micrograph/micro-sbom-export'

const store = new MicroSBOMStore((id: string) => id)

const lodash = store.add({ kind: 'package', id: 'lodash@4.17.21' })
const usesLodash = store.add({ kind: 'dependency', package: lodash })
const main = store.add({ kind: 'dependencyGroup', name: 'main', direct: [usesLodash] })
const app = store.add({ kind: 'member', key: '.', dependencyGroups: [main] })
const workspace = store.add({ kind: 'workspace', root: app, members: [app] })
const producer = store.add({ kind: 'producer', tool: 'example', workspaces: [workspace] })

const overlays = new MicroSBOMOverlays(store, MICRO_SBOM_OVERLAYS)
overlays.set('definedAt', [producer, workspace, app], { file: 'package.json' })

for await (const chunk of exportMicroSBOM(overlays, { encoding: 'micrograph' })) {
  process.stdout.write(chunk)
}
```

writes:

```json
[{"spec":"micro-sbom","type":"header","version":1},{"id":"lodash@4.17.21","type":"package"},{"package":1,"type":"dependency"},{"direct":[2],"name":"main","type":"dependencyGroup"},{"dependencyGroups":[3],"key":".","type":"member"},{"members":[4],"root":4,"type":"workspace"},{"tool":"example","type":"producer","workspaces":[5]},{"entries":[[{"file":"package.json"}]],"name":"definedAt","scope":[6,5],"subjects":1,"type":"overlay"}]
```

- `MicroSBOMOverlays.load` reads a document back.
- `validateMicroSBOM` checks it against the spec.
- `exportMicroSBOM` (`micro-sbom-export`) streams the micrograph or the macrograph as text.
- `importMicroSBOM` (`micro-sbom-import`) reads either back, telling which from the text.
- `microSBOMMacrograph` (`macrograph`) gives the macrograph as an object; `macrographText` lays it out.

## Use

- Hosts use it as a git submodule and pnpm workspace package, `@socketsecurity/micrograph`.
- No runtime dependencies; imports nothing from its host. `setYieldHook` (`yield`) lets a host yield during long walks.
- Node 22.12+, so CommonJS hosts can `require()` it.

## Modules

Subpaths of `@socketsecurity/micrograph`.

- `graph-spec`: `compileGraphSpec` compiles a spec from the JSON its value stringifies to. It refuses lone surrogates and noncharacters (I-JSON, RFC 7493 §2.1) and two kinds of one name.
- `graph-builder`: `GraphBuilder` builds, loads, composes and writes documents of any spec. `MicroSBOMStore` is it over MicroSBOM.
- `graph-rebind`: `rebindGraphOverlays` carries overlays to a new document by the spec's `rebinding`.
- `graph-validate`: `validateGraph` checks a document against its spec. Readers refuse a document that is not I-JSON with `GraphTextError` (spec §3).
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
- `loadGraphQueryNative` (`graph-query-native`) loads a build of the same version; `GraphQueryEngine` takes it and the document's bytes, and refuses their text as the TS readers do, repeated member names too.
- `NativeSpec` compiles a spec's JSON text as `compileGraphSpec` compiles its value, and also refuses duplicate member names and numbers beyond binary64's range (RFC 7493 §2.2–2.3).
- An answer's subject sets and universes keep their engine alive; subjects list in their kind's order (spec §8).
- A subject set is rows per anchor and prefix, each a bitset over the ends listed there.
- Steps: a set operation costs one per row and bitset word; every loop over subjects, one per subject; a list the subject index builds, one per node and edge it reads.
- Releases tagged `native-v<version>`: Linux (glibc) and macOS, x64 and arm64, with SHA-256 sums.
- `pnpm run build:native` (needs Rust) builds `target/micrograph-native.node` for the tests; `MICROGRAPH_NATIVE=<path>` picks another.
- One query or listing per engine at a time on libuv's pool; raise `UV_THREADPOOL_SIZE` for many engines.
- `micrograph-bench`: a query's peak heap and each engine part's share. `cargo run --release -p micrograph-bench -- <spec> <document> <queries> <name>`; spec as its JSON, queries `[{ name, node }]`.

## Development

- `pnpm install`, `pnpm run build:native`, `pnpm run typecheck`, `pnpm test`.
- Specs: `src/format/micro-sbom-spec.json` plus one per overlay set; `pnpm run generate` rewrites the generated types.
