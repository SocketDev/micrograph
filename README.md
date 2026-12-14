<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/banner-dark.svg">
    <img src="docs/banner-light.svg" alt="μgraph" width="580">
  </picture>
</p>

A spec language and engine for graphs as facts. A spec declares sorts of terms and the predicates over them; a document is a set of facts, each a predicate applied to terms. The engine builds, composes, validates and queries documents of any spec.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/minimal-banner-dark.svg">
    <img src="docs/mascot/minimal-banner-light.svg" alt="Minimal" height="110">
  </picture>
  <br>
  Additive: nothing stated is ever removed<br>
  Immutable: nothing stated ever changes<br>
  Plain JSON, zero runtime dependencies
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/lossless-banner-dark.svg">
    <img src="docs/mascot/lossless-banner-light.svg" alt="Lossless" height="110">
  </picture>
  <br>
  Every stated fact kept exactly, nothing dropped or invented<br>
  Each producer's graph kept exactly as stated, never blended
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/composable-banner-dark.svg">
    <img src="docs/mascot/composable-banner-light.svg" alt="Composable" height="110">
  </picture>
  <br>
  Compose any two graphs of one spec: every fact both state is kept<br>
  Commutative, associative, idempotent
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/extensible-banner-dark.svg">
    <img src="docs/mascot/extensible-banner-light.svg" alt="Extensible" height="110">
  </picture>
  <br>
  Type-safe terms and predicates, with customizable specs<br>
  New predicates without a version bump<br>
  Readers read what they know and skip the rest
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/lightweight-banner-dark.svg">
    <img src="docs/mascot/lightweight-banner-light.svg" alt="Lightweight" height="110">
  </picture>
  <br>
  Minimal file size, minimal memory footprint<br>
  A node is its data: no ids added, no duplicates
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/fast-banner-dark.svg">
    <img src="docs/mascot/fast-banner-light.svg" alt="Fast" height="110">
  </picture>
  <br>
  Native Rust engine over compact bitsets<br>
  Answers stream in chunks
</p>

## MicroSBOM

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/micro-sbom-dark.svg">
    <img src="docs/micro-sbom-light.svg" alt="MicroSBOM" width="360">
  </picture>
</p>

[MicroSBOM](docs/micro-sbom.md) is the first spec built on μgraph. It records how software was resolved: packages, dependencies, groups, members and workspaces are terms; `dependsOn`, `direct`, `member` and anything else a tool knows are predicates over them. A producer's facts are one graph. A package id is an opaque string the host chooses. More in [examples/](examples), as micrographs and macrographs.

```ts
import { exportMicroSBOM } from '@socketsecurity/micrograph/fact-document'
import { microSBOMBuilder } from '@socketsecurity/micrograph/micro-sbom-facts'

const b = microSBOMBuilder()
const producer = b.producer({ tool: 'example' })
const workspace = producer.workspace()
const app = workspace.member('.').root()
const express = workspace.dependency('express@4.21.2')
const debug = workspace.dependency('debug@2.6.9')
app.group('main').direct(express)
express.dependsOn(debug)
b.state.definedAt(app, { file: 'package.json' })
await workspace.commit()

process.stdout.write(await exportMicroSBOM(await b.finish()))
```

The API is generated from the spec's declarations: handles are its sorts, methods its predicates, and each statement is typed by its predicate's declaration.

writes:

```json
{
  "spec": "micro-sbom",
  "version": 1,
  "w": [
    ".",
    "debug@2.6.9",
    "example",
    "express@4.21.2",
    "main"
  ],
  "f": {
    "d": "10",
    "i": "01",
    "n": "04",
    "p": "0113"
  },
  "g": [
    {
      "t": "2",
      "m": "00",
      "r": "00",
      "g": "000",
      "definedAt": [
        "00",
        {
          "file": [
            "package.json"
          ]
        }
      ]
    }
  ]
}
```

Queries ([query language](docs/query-language.md)) are typed from the same declarations; `tsc` refuses a predicate, sort, arity or value they do not declare:

```ts
import { factEngine } from '@socketsecurity/micrograph/fact-engine'
import { microSBOMQueries } from '@socketsecurity/micrograph/micro-sbom-facts'

const q = microSBOMQueries()
const engine = await factEngine(document)
const read = q.match(($) => {
  const [, key, group] = $.group()
  const [, dependency] = $.walk.group(group)
  const [, id] = $.package(dependency)
  return [key, id]
})
const answer = await engine.run(read)
```

- A `match` callback only builds patterns: it runs again wherever `$.rows` reads its rows.
- `$.rows` does not read a `sources` op's rows; match the partition instead.
- Answers name words by index: `document.word(index)` reads one, `document.wordOf(text)` finds one.
- `lockfileFormBreaks(document)` lists workspaces not in lockfile form (W13).

A client declares its own predicates in a JSON file of the writer's form and generates a module of them: `DECLARATIONS`, `Scope`, `Statements`, `queries()` and `builder()`. A dotted name is a namespace, as in `$.example.scope()` and `b.state.example.scope(group, 'test')`:

```ts
import { readFileSync, writeFileSync } from 'node:fs'
import { generateMicroSBOMModule } from '@socketsecurity/micrograph/fact-generate'

const declarations = JSON.parse(readFileSync('facts.json', 'utf8'))
writeFileSync('facts.generated.ts', generateMicroSBOMModule(declarations, { source: 'facts.json' }))
```

`checkMicroSBOMModule(declarations, 'facts.generated.ts', { source: 'facts.json' })`, in the client's own tests, throws when the module is stale. An engine reads the predicates the document declares, or those `factEngine(document, { predicates: DECLARATIONS })` gives; `document.declarations()` lists the document's.
