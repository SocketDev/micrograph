# Design principles

Every spec, format and engine change keeps these. A change to what a document states or how it is read is a maintainer decision.

## Lossless

- A document holds exactly what its inputs state: nothing dropped, derived or invented.
- Each subgraph is kept as stated, never blended: no rule reads one subgraph through another.
- Ecosystem rules are applied by the producer, which states their result, or by an assembler; never by a reading rule.

## Facts

- Facts stand alone: a fact relates terms and has no identity, order or position.

## Core and overlays

- The core graph is the resolved graph: identity and structure only.
- Every other fact is an overlay on the occurrence it varies with.
- Metadata never splits or adds a node.

## Indirection

- Every dependency is on a dependency node, never on a package or member directly, so views differ without restating packages and without conflation.
- A dependency's `dependsOn` alone states what it brings in; a module dependency's `member` edge only names the member.

## Additive and immutable

- Nothing stated is removed or changed: a graph only gains nodes, an overlay set only gains values.
- Removing means producing a new document without those records.

## Composable

- One graph per part, unioned into the whole: commutative, associative, idempotent.
- Composing any two graphs of one spec keeps every fact both state; disagreeing values are kept as claims.
- Adding valid input to a store never refuses, whatever the store holds or the order inputs arrive in. Only invalid input, or input of another spec, is refused; or, where the host sets an engine memory limit, input that would take the engine past it, which then writes nothing.

## Extensible

- New node kinds, edges and overlays need no version bump.
- Readers read what they know and skip the rest.

## Lightweight and fast

- Minimal file size and memory: a node is its data, with no ids added and no duplicates.
- Bounded memory: answers stream, independent of their size.
