# Design principles

Every spec, format and engine change keeps these. A change to what a document states or how it is read is a maintainer decision.

## Lossless

- A document holds exactly what its inputs state: nothing dropped, derived or invented.
- Each producer's graph is kept as stated, never blended: no rule reads one graph through another.
- Ecosystem rules are applied by the producer, which states their result, or by an assembler; never by a reading rule.

## Terms and facts

- Terms have identity: words, nodes and values. Facts relate terms and have none: no id, order or position.
- A node is what its identifying facts say; every other fact belongs to one producer's graph.
- Core and metadata are one form: a fact takes the columns that place it, the occurrence it varies with.
- No fact is about a fact: terms precede facts, nothing refers forward.

## Indirection

- Every dependency is on a dependency node, never on a package or member directly, so views differ without restating packages and without conflation.
- A dependency's `dependsOn` alone states what it brings in; a module dependency's `module` key only names the member.

## Additive and immutable

- Nothing stated is removed or changed: a document only gains facts.
- Removing means producing a new document without those facts.

## Composable

- One graph per part, unioned into the whole: commutative, associative, idempotent.
- Composing any two graphs of one spec keeps every fact both state; disagreeing values are kept as claims.
- Adding valid input to a store never refuses, whatever the store holds or the order inputs arrive in. Only invalid input, or input of another spec, is refused; or, where the host sets an engine memory limit, input that would take the engine past it, which then writes nothing.

## Extensible

- New predicates need no version bump.
- Readers read what they know and skip the rest.

## Queries

- Safe and stratified: every variable is bound by a stated fact, recursion is only the built-in closure over existing terms, `except` applies only to a finished sub-query, and no query creates a term; every query ends with one answer.

## Lightweight and fast

- Minimal file size and memory: a node is its data, with no ids added and no duplicates.
- Bounded memory: answers stream, independent of their size.
