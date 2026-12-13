# Design principles

Every spec, format and engine change keeps these. A change to what a document states or how it is read is a maintainer decision.

## Lossless

- A document holds exactly what its inputs state: nothing dropped, derived or invented.
- Each subgraph is kept as stated, never blended: no rule reads one subgraph through another.
- Ecosystem rules are applied by the producer, which states their result, or by an assembler; never by a reading rule.

## Core and overlays

- The core graph is the resolved graph: identity and structure only.
- Every other fact is an overlay on the occurrence it varies with.
- Metadata never splits or adds a node.

## Indirection

- Every dependency is on a dependency node, never on a package or member directly, so views differ without restating packages and without conflation.
- A dependency's `dependsOn` alone states what it brings in; a module dependency's `member` edge only names the member.

## Composable

- One graph per part, unioned into the whole: commutative, associative, idempotent.
- Composition refuses nothing its inputs state; disagreeing values are kept as claims.

## Extensible

- New node kinds, edges and overlays need no version bump.
- Readers read what they know and skip the rest.

## Lightweight and fast

- Minimal file size and memory: a node is its data, with no ids added and no duplicates.
- Bounded memory: answers stream, independent of their size.
