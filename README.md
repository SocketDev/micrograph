<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/banner-dark.svg">
    <img src="docs/banner-light.svg" alt="μgraph" width="580">
  </picture>
</p>

A spec language and engine for graphs. A spec declares node kinds, edges, walks and overlays; the engine builds, composes, validates and queries graphs of any spec.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/minimal-banner-dark.svg">
    <img src="docs/mascot/minimal-banner-light.svg" alt="Minimal" height="110">
  </picture>
  <br>
  Only node kinds and edges are required, so any tool can write a valid graph<br>Licenses, hashes and advisories are optional overlays: state what you know, nothing more<br>Readers skip overlays they don't know, so specs grow without breaking old tools
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/composable-banner-dark.svg">
    <img src="docs/mascot/composable-banner-light.svg" alt="Composable" height="110">
  </picture>
  <br>
  Graphs from different tools and builds merge by union, in any order, any number of times<br>Shared dependencies are stored once, so size follows what is distinct, not what repeats<br>Equal graphs are equal bytes, so a hash identifies a graph
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/lightweight-banner-dark.svg">
    <img src="docs/mascot/lightweight-banner-light.svg" alt="Lightweight" height="110">
  </picture>
  <br>
  One flat JSON array with positions as references: small on disk, quick to load, written as a stream<br>Every string and repeated subtree is written once, so repetitive SBOMs shrink the most<br>Expands to a nested macrograph for people to read, and imports back without loss
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/fast-banner-dark.svg">
    <img src="docs/mascot/fast-banner-light.svg" alt="Fast" height="110">
  </picture>
  <br>
  Queries run in a native Rust engine over compact bitsets, with no database or server<br>Answers stream in chunks, so hosts can process them as they arrive<br>Each query runs within a memory budget, so a huge graph cannot exhaust the host
</p>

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

### Sizes

MicroSBOM micrographs and macrographs against CycloneDX and SPDX.

<!-- sizes 24d14f866a421dd8 aaecc6b042e77548 -->
| Input | micrograph | macrograph | CycloneDX JSON | CycloneDX XML | SPDX JSON | SPDX tag-value |
|---|---:|---:|---:|---:|---:|---:|
| [minikube 1.23.1](https://raw.githubusercontent.com/CycloneDX/cyclonedx-gomod/d304d8972498c45eaa8c3ba4eb2fc7946f56a0ab/examples/mod_minikube-v1.23.1.bom.json) (cyclonedx-gomod, a development build) | 87.5 kB / 13.8 kB | 130.8 kB / 14.2 kB | 147.2 kB / 15.0 kB | 211.9 kB / 15.5 kB | *128.5 kB / 6.3 kB* | *103.5 kB / 6.5 kB* |
| [juice-shop 14.1.1](https://raw.githubusercontent.com/CycloneDX/cyclonedx-node-npm/06fa12e65ddfaea6fc17ebaf99ce0a99e412e8e4/demo/juice-shop/example-results/flat/bom.1.6.json) (cyclonedx-npm 3.1.0) | 1.24 MB / 139.3 kB | 1.51 MB / 142.7 kB | 1.45 MB / 145.2 kB | 2.07 MB / 147.6 kB | *496.3 kB / 21.9 kB* | *437.2 kB / 22.8 kB* |
| [camel 4.25.0-SNAPSHOT](https://raw.githubusercontent.com/apache/camel/53a79d98d8f97af2990b85b53a983da2fc9f6c1a/camel-sbom/camel-sbom.json) (cyclonedx-maven-plugin 2.9.3) | 5.23 MB / 1.18 MB | 6.54 MB / 1.22 MB | 6.86 MB / 1.23 MB | 8.92 MB / 1.24 MB | *2.57 MB / 89.3 kB* | *2.02 MB / 92.4 kB* |
| [spdx-gradle-plugin 0.14.0](https://raw.githubusercontent.com/spdx/spdx-gradle-plugin/209e21f5ba0ea15b0b260f71b18d86c5ce554949/example.spdx.json) (spdx-gradle-plugin) | 35.1 kB / 4.8 kB | 36.3 kB / 4.7 kB | *13.3 kB / 1.3 kB* | *17.9 kB / 1.4 kB* | 31.2 kB / 4.3 kB | 27.3 kB / 4.2 kB |

Raw / brotli quality 11. JSON without whitespace; XML by cyclonedx-cli 0.33.1, tag-value by SPDX tools-java 2.0.7; italic: the other format, carrying each package's name, version and purl.
<!-- /sizes -->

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
