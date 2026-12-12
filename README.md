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
  Type-safe nodes and edges, with customizable specs<br>
  Zero runtime dependencies<br>
  Plain JSON, readable by any JSON parser
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/lossless-banner-dark.svg">
    <img src="docs/mascot/lossless-banner-light.svg" alt="Lossless" height="110">
  </picture>
  <br>
  Every stated fact kept exactly, nothing dropped or invented<br>
  Each subgraph kept exactly as stated, never blended
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/composable-banner-dark.svg">
    <img src="docs/mascot/composable-banner-light.svg" alt="Composable" height="110">
  </picture>
  <br>
  One graph per part, unioned into the whole<br>
  Same result in any order, nothing recomputed<br>
  Shared nodes and subgraphs stored once
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/extensible-banner-dark.svg">
    <img src="docs/mascot/extensible-banner-light.svg" alt="Extensible" height="110">
  </picture>
  <br>
  New node kinds, edges and overlays, no new version<br>
  Older readers skip what they don't know, read the rest the same
</p>

<p align="center">
  <br>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/mascot/lightweight-banner-dark.svg">
    <img src="docs/mascot/lightweight-banner-light.svg" alt="Lightweight" height="110">
  </picture>
  <br>
  References are indices, not repeated ids<br>
  Each string and subgraph written once<br>
  Expands for reading, imports back losslessly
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

[MicroSBOM](docs/micro-sbom.md) is the first spec built on μgraph. It records how software was resolved: packages, dependencies, dependency groups, members, workspaces and producers, plus anything else a tool knows as overlays. A package id is an opaque string the host chooses. More in [examples/](examples), as micrographs and macrographs.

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
{
  "spec": "micro-sbom",
  "version": 1,
  "k": [
    {
      "i": "lodash@4.17.21"
    }
  ],
  "d": [
    {
      "p": 0
    }
  ],
  "g": [
    {
      "d": [
        0
      ],
      "n": "main"
    }
  ],
  "m": [
    {
      "d": [
        0
      ],
      "k": "."
    }
  ],
  "w": [
    {
      "m": [
        0
      ],
      "r": 0
    }
  ],
  "p": [
    {
      "t": "example",
      "w": [
        0
      ]
    }
  ],
  "o": [
    {
      "e": [
        [
          0
        ]
      ],
      "n": "definedAt",
      "s": [
        0,
        0
      ],
      "u": 1
    },
    {
      "e": [
        "package.json"
      ],
      "n": "definedAt//file",
      "s": [],
      "u": 1
    }
  ]
}
```
