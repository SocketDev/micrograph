<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/banner-dark.svg">
    <img src="docs/banner-light.svg" alt="μgraph" width="580">
  </picture>
</p>

A spec language and engine for graphs. A spec declares node kinds, edges, walks and overlays; the engine builds, composes, validates and queries graphs of any spec.

<table>
<tr>
<td align="center" width="180"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/mascot/minimal-dark.svg"><img src="docs/mascot/minimal-light.svg" alt="Mu beside Mu reduced to eight nodes and seven edges" height="130"></picture></td>
<td><b>Minimal</b><br>A spec declares node kinds and edges; everything else is an optional, named overlay. Rich SBOM's core is seven node kinds. Licenses, hashes and advisories are overlays, and a reader skips the ones it doesn't know.</td>
</tr>
<tr>
<td align="center" width="180"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/mascot/composable-dark.svg"><img src="docs/mascot/composable-light.svg" alt="One giraffe body shared by two different necks and heads" height="130"></picture></td>
<td><b>Composable</b><br>Graphs merge by union, in any order, any number of times, and equal parts are stored once. Three Apache Camel SBOMs with 7,164 distinct packages compose into one 14.4 MB micrograph, against 20.6 MB for their three CycloneDX JSON files (2.0 MB against 3.4 MB with brotli).</td>
</tr>
<tr>
<td align="center" width="180"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/mascot/lightweight-dark.svg"><img src="docs/mascot/lightweight-light.svg" alt="Mu dangling below a pink balloon" height="130"></picture></td>
<td><b>Lightweight</b><br>One flat JSON array: references are positions, strings and subtrees are written once. Camel's 3,730 packages take 5.23 MB as a micrograph, against 6.86 MB as CycloneDX JSON and 8.92 MB as XML.</td>
</tr>
<tr>
<td align="center" width="180"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/mascot/fast-dark.svg"><img src="docs/mascot/fast-light.svg" alt="Mu galloping along a graph path that lights up behind it" height="130"></picture></td>
<td><b>Fast</b><br>Queries run natively in Rust over hybrid bitsets. Answers stream, and every run has a memory budget, so memory stays bounded however large the answer.</td>
</tr>
</table>

- **Micrograph** (μgraph): a graph's document, one flat JSON array; its header names the spec.
- **Macrograph**: the same graph expanded for reading; imports back to its micrograph.
- **Minimal core:** a spec's kinds and edges; everything else is overlays, named and optional. Readers skip ones they don't know; hosts add their own.
- **Flat:** references are positions. Written as a stream.
- **Shared:** equal subtrees are one record.
- **Canonical:** one order and encoding, so equal graphs are equal bytes.
- **Composes by union:** graphs written apart merge into one, in any order, any number of times. Commutative, associative, idempotent.

Query language: [docs/query-language.md](docs/query-language.md).

## Example: Rich SBOM

[Rich SBOM](docs/rich-sbom.md) is a spec for how software was resolved: packages, dependencies, dependency groups, members, workspaces and producers, plus anything else a tool knows as overlays. A package id is an opaque string the host chooses. More in [examples/](examples), as micrographs and macrographs.

```ts
import { RichSBOMStore } from '@socketsecurity/micrograph/store'
import { RichSBOMOverlays } from '@socketsecurity/micrograph/overlay'
import { RICH_SBOM_OVERLAYS } from '@socketsecurity/micrograph/overlay-registry'
import { exportRichSBOM } from '@socketsecurity/micrograph/rich-sbom-export'

const store = new RichSBOMStore((id: string) => id)

const lodash = store.add({ kind: 'package', id: 'lodash@4.17.21' })
const usesLodash = store.add({ kind: 'dependency', package: lodash })
const main = store.add({ kind: 'dependencyGroup', name: 'main', direct: [usesLodash] })
const app = store.add({ kind: 'member', key: '.', dependencyGroups: [main] })
const workspace = store.add({ kind: 'workspace', root: app, members: [app] })
const producer = store.add({ kind: 'producer', tool: 'example', workspaces: [workspace] })

const overlays = new RichSBOMOverlays(store, RICH_SBOM_OVERLAYS)
overlays.set('definedAt', [producer, workspace, app], { file: 'package.json' })

for await (const chunk of exportRichSBOM(overlays, { encoding: 'micrograph' })) {
  process.stdout.write(chunk)
}
```

writes:

```json
[{"spec":"rich-sbom","type":"header","version":1},{"id":"lodash@4.17.21","type":"package"},{"package":1,"type":"dependency"},{"direct":[2],"name":"main","type":"dependencyGroup"},{"dependencyGroups":[3],"key":".","type":"member"},{"members":[4],"root":4,"type":"workspace"},{"tool":"example","type":"producer","workspaces":[5]},{"at":[0],"entries":[[{"file":"package.json"}]],"name":"definedAt","scope":[6,5],"subjects":1,"type":"overlay"}]
```

- `RichSBOMOverlays.load` reads a document back.
- `validateRichSBOM` checks it against the spec.
- `exportRichSBOM` (`rich-sbom-export`) streams the micrograph or the macrograph as text.
- `importRichSBOM` (`rich-sbom-import`) reads either back, telling which from the text.
- `richSBOMMacrograph` (`macrograph`) gives the macrograph as an object; `macrographText` lays it out.

### Sizes

Rich SBOM micrographs and macrographs against CycloneDX and SPDX.

<!-- sizes 4440f4c979b741d8 df8beaff8b3f3633 -->
| Input | micrograph | macrograph | CycloneDX JSON | CycloneDX XML | SPDX JSON | SPDX tag-value |
|---|---:|---:|---:|---:|---:|---:|
| [minikube 1.23.1](https://raw.githubusercontent.com/CycloneDX/cyclonedx-gomod/d304d8972498c45eaa8c3ba4eb2fc7946f56a0ab/examples/mod_minikube-v1.23.1.bom.json) (cyclonedx-gomod, a development build) | 89.4 kB / 13.9 kB | 130.8 kB / 14.3 kB | 147.2 kB / 15.0 kB | 211.9 kB / 15.5 kB | *128.5 kB / 6.3 kB* | *103.5 kB / 6.5 kB* |
| [juice-shop 14.1.1](https://raw.githubusercontent.com/CycloneDX/cyclonedx-node-npm/06fa12e65ddfaea6fc17ebaf99ce0a99e412e8e4/demo/juice-shop/example-results/flat/bom.1.6.json) (cyclonedx-npm 3.1.0) | 1.24 MB / 139.4 kB | 1.51 MB / 142.7 kB | 1.45 MB / 145.2 kB | 2.07 MB / 147.6 kB | *496.3 kB / 21.9 kB* | *437.2 kB / 22.8 kB* |
| [camel 4.25.0-SNAPSHOT](https://raw.githubusercontent.com/apache/camel/53a79d98d8f97af2990b85b53a983da2fc9f6c1a/camel-sbom/camel-sbom.json) (cyclonedx-maven-plugin 2.9.3) | 5.23 MB / 1.18 MB | 6.54 MB / 1.22 MB | 6.86 MB / 1.23 MB | 8.92 MB / 1.24 MB | *2.57 MB / 89.3 kB* | *2.02 MB / 92.4 kB* |
| [spdx-gradle-plugin 0.14.0](https://raw.githubusercontent.com/spdx/spdx-gradle-plugin/209e21f5ba0ea15b0b260f71b18d86c5ce554949/example.spdx.json) (spdx-gradle-plugin) | 35.2 kB / 4.8 kB | 36.3 kB / 4.7 kB | *13.3 kB / 1.3 kB* | *17.9 kB / 1.4 kB* | 31.2 kB / 4.3 kB | 27.3 kB / 4.2 kB |

Raw / brotli quality 11. JSON without whitespace; XML by cyclonedx-cli 0.33.1, tag-value by SPDX tools-java 2.0.7; italic: the other format, carrying each package's name, version and purl.
<!-- /sizes -->

## Use

- Hosts use it as a git submodule and pnpm workspace package, `@socketsecurity/micrograph`.
- No runtime dependencies; imports nothing from its host. `setYieldHook` (`yield`) lets a host yield during long walks.
- Node 22.12+, so CommonJS hosts can `require()` it.

## Modules

Subpaths of `@socketsecurity/micrograph`.

- `graph-spec`: `compileGraphSpec` compiles a spec from the JSON its value stringifies to. It refuses lone surrogates and noncharacters (I-JSON, RFC 7493 §2.1) and two kinds of one name.
- `graph-builder`: `GraphBuilder` builds, loads, composes and writes documents of any spec. `RichSBOMStore` is it over Rich SBOM.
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
- Specs: `src/format/rich-sbom-spec.json` plus one per overlay set; `pnpm run generate` rewrites the generated types.
