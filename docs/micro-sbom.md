# MicroSBOM

MicroSBOM is a spec of graphs as facts. It declares sorts of terms and the predicates over them; a document is a set of facts, each a predicate applied to terms. Producers each state one graph; documents compose by union. A document is written as a micrograph (§3) and shown to people as a macrograph (§3a). An assembler projects a document into another format (§7).

## 0. Vocabulary

| Name | Meaning |
|---|---|
| term | a word, node or value |
| word | a string term: a package id, member key, group name, path, tool name |
| node | an unnamed term: a `dependency`, `group` or `workspace`; numbered by the writer |
| value | a typed literal (§8); its identity is its content, inner order included |
| sort | the kind of a term: `word`, `dependency`, `group`, `workspace`, or a value type |
| predicate | a name with a signature: a sort per column; not a term |
| fact | a predicate applied to terms; not a term, so no fact is about a fact |
| relation | all facts of one predicate in a graph, or in `define` |
| graph | one producer's facts |
| identifying predicate | one whose facts define what a node is |
| declaration | a predicate's signature, by the spec or a host |

| MicroSBOM name | Meaning |
|---|---|
| package | a package the resolution chose, named by an opaque word the host chooses |
| dependency | a node: one package or module and the dependencies it brings in |
| module | a dependency on a member, named by the member's key |
| group | a node: a named set of direct dependencies of a member resolved together |
| workspace | a node local to its graph: a root member and the members resolved with it |
| member | a first-party unit of a workspace, named by its key in that workspace |
| producer | what states a graph's facts: a tool run on an input, or a program stating facts of its own; its facts are one graph |

## 1. Model

- A document is a conjunction of facts, with no negation. Words and values are constants; a node is existential: it stands for what its identifying facts describe (§5). Adding a fact never makes a fact false; no set of facts is inconsistent. Every stated fact is true, two that contradict each other included.
- **Terms** are words, nodes and values. A fact refers only to terms. Words and nodes are written before every fact (§3), so no fact refers forward and no record loops through another.
- **Facts have no identity, order or position.** A relation is a set; two equal facts are one. Order, where a producer states one, is a predicate of its own.
- **Identifying facts** are document-wide, in `define`; every other fact belongs to one graph. A graph is a producer: its facts and nothing else. Composition is union (§6).
- **Nodes.** A dependency or group node is what its identifying facts say: two nodes with the same identifying facts are one node (§5). A workspace is local to its graph and has no identifying facts: workspace 0 of one graph and workspace 0 of another are two workspaces.
- **Cycles.** `dependsOn` facts may form cycles; the grammar cannot forbid them and readers never refuse them.
- **Predicates.** The spec declares some predicates (below), a host declares others (§8), in one declaration form. A reader skips a relation of a predicate it does not know (§9).

### Identifying predicates (`define`)

| Predicate | Signature | States |
|---|---|---|
| `package` | (dependency, word) | the dependency is on the package of that id |
| `module` | (dependency, word) | the dependency is on the member of that key, in the workspace that reaches it |
| `dependsOn` | (parent: dependency, child: dependency) | the parent brings in the child |
| `name` | (group, word) | the group's name |
| `direct` | (group, dependency) | a direct dependency of the group |
| `replaced` | (group, from: dependency, to: dependency) | reading the group, an edge to `from` goes to `to` |
| `unresolved` | (dependency \| group) | more may exist than the node lists |
| `incomplete` | (dependency \| group) | more exist than the node lists; so more may exist: it implies `unresolved` |

### Stated predicates (a graph)

| Predicate | Signature | States |
|---|---|---|
| `tool` | (word) | the producer's tool |
| `source` | (word) | the producer's input, a path |
| `run` | (word) | which run of the tool on that input |
| `member` | (workspace, key: word) | the workspace has the member |
| `root` | (workspace, key: word) | the member is the workspace's root |
| `memberPackage` | (workspace, key: word, package: word) | the member is the package |
| `group` | (workspace, key: word, group) | the member has the group |
| `unreached` | (workspace, dependency) | a dependency the workspace's members record that no group reads (§5) |

- A member is no node: it is its workspace and key. A module dependency names the key; what it brings in is its own `dependsOn`.
- **Who states a graph.** `generatedBy` (§8) names the program. `tool`, `source` and `run` are stated where a resolver ran; a host's own facts form a graph that states `generatedBy` and no `tool`. Every graph predicate is optional.
- **Lists that may not be all.** A node with no `unresolved` fact states that its `dependsOn`, or `direct`, are all it brings in. `incomplete` states that more exist, so an `incomplete` node is `unresolved` whether or not that fact is written.
- **Reading a group.** A group's tree starts at its `direct` dependencies and follows `dependsOn`, where an edge to a `from` of one of the group's `replaced` facts goes to each of its `to`s. A workspace's `unreached` are read with no replacements.

## 2. Notation

This is a context-free grammar in EBNF, over JSON values instead of characters.

| Form | Meaning |
|---|---|
| `A ::= …` | a production |
| `X \| Y` | either form; the value tells which |
| `{ k: T, k?: T }` | a JSON object with exactly these members; `?` marks an optional member |
| `[A, B*, …]` | a JSON array of these elements, in this order; `*` marks zero or more |
| `[T*]`, `[T+]` | a JSON array of zero or more, or one or more, `T` |
| `Nat` | a JSON integer ≥ 0 and below 2^128, written without fraction or exponent |
| `String`, `Json` | any JSON string; any JSON value |
| `Numbers` | a JSON string of numerals (§3 Numbers) |
| `-- …` | a comment |

A context-free grammar cannot say that a number names a term or that two facts differ. §4 states those rules.

## 3. Micrograph

```ebnf
Micrograph  ::= { spec: "micro-sbom", version: 1,
                  words: [String*],
                  strings?: [String+],
                  declarations?: [Declaration+],
                  values?: { (TableKey: Column)+ },
                  define: Facts,
                  graphs: [Graph*] }
Facts       ::= { (Predicate: Tuples)* }
Graph       ::= { (Predicate: Tuples)*,                  -- §1's predicates
                  contexts?: [Numbers+],
                  (Predicate: Tuples)* }                 -- §8's predicates
Tuples      ::= Numbers                                  -- every column in Numbers
              | [Numbers, Inline+]                       -- some value columns inline
              | [Nat, Numbers] | [Nat, Numbers, Inline+] -- context from `contexts`
Inline      ::= Column | ""                              -- "": that column is in Numbers
Declaration ::= { name: String, columns: [ColumnType+], uses?: [Nat+] }
              | { name: String, value: Type, uses?: [Nat+] }  -- a named type
ColumnType  ::= "word" | "dependency" | "group" | "workspace"
              | [Sort, Sort+]                            -- a union of term sorts
              | Type                                     -- a value column (§8)
Predicate   ::= String    -- a spec predicate's key, or a declared predicate's name
```

- **Keys.** `words` `w`, `strings` `s`, `declarations` `e`, `values` `v`, `define` `f`, `graphs` `g`, `contexts` `#`; in a declaration `name` `n`, `columns` `c`, `value` `v`, `uses` `u`. Spec predicates by key: in `define` `package` `p`, `module` `m`, `dependsOn` `d`, `name` `n`, `direct` `i`, `replaced` `r`, `unresolved` `u`, `incomplete` `c`; in a graph `tool` `t`, `source` `s`, `run` `n`, `member` `m`, `root` `r`, `memberPackage` `p`, `group` `g`, `unreached` `e`. A declared predicate's key is its name, or `name#i` where the name is any one-letter key above, of the document, a declaration or a predicate, or another predicate's name, spec or declared, *i* its place among the predicates of that name, spec predicates first, then in declaration order.
- **No node counts.** A node is a number in a column of its sort; a node no fact names states nothing. So the document writes no node count.
- **Sections in order**, each before what refers to it: words, strings, declarations, value tables, `define`, graphs. An empty one is left out, but `words`, `define` and `graphs`.
- **A graph in order:** §1's relations first, since other relations' universes (Positions) depend on them, in §1's order; then `contexts`; then §8's relations, by key in code-unit order.
- **Words** are the document's word terms, distinct, in code-unit order. A word column holds indices into `words`.
- **Strings** are the strings value columns hold (§8 Columns) that occur at least twice where written, distinct, in code-unit order. Every other value string is written in place.
- **Text.** Its text is I-JSON (RFC 7493): UTF-8 with no lone surrogate or noncharacter in a string or member name (RFC 7493, section 2.1), no number's magnitude past binary64's range (section 2.2's SHOULD NOT, required here; precision is not checked), and no object repeating a member name (section 2.3). Its arrays and objects nest at most `GRAPH_MAX_DEPTH` (64) deep: each one level deeper than the array or object holding it, the outermost at 1. Readers refuse other text before reading any fact.

### Numbers

- A numeral is a natural below 2^128 in bijective mixed radix: a last digit from the 32 of `0123456789abcdefghijklmnopqrstuv`, after *k* ≥ 0 digits from the 56 of `` wxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_-!#$%'()*+,/:;=?@[]^`{|}~ ``, in that order. Numerals with *k* digits before the last follow those with fewer: the first 32 have none, the next 32·56 one. So a numeral ends at its last digit, and numerals are written with no separator.
- `.` and a numeral *k* after a numeral repeat it *k* more times. A writer repeats where it is shorter than writing the run out, and nowhere else.
- `Numbers` that start with `&` hold positions (Positions).

### Tuples

- A relation's tuples are numbers, one per column: a word's index, a node's number, a workspace's number in its graph, a union column's term as *n*·*k* + *j*: *n* the term's number in its own sort, *j* its sort's place among the union's *k* sorts in the order word, dependency, group, workspace, and a value column's code (§8). A column of a type with one value (`true`, `null`) is not written.
- **Order.** Tuples sorted ascending by their `Numbers` columns, column by column, then by their columns in place, column by column, a value by its canonical JSON in code-unit order.
- **Columns.** `Numbers` holds every column but those written in place, column after column; a reader takes the tuple count from its length and the number of its columns. The first column is written as gaps: each tuple's value less the previous tuple's, the first's less 0. A later column is written as the difference from the previous tuple's value where the tuple has the previous one's values in every earlier `Numbers` column, else as its value.
- **In place.** A table-type value column is written in place, as a column (§8), where that is shorter than the column of the relation's distinct values plus their codes; else, and on a tie, as codes into its table. `[Numbers, Inline+]` has one entry per value column, `""` for one written as codes.
- **The measure**, in bytes of JSON text, on that relation alone: in place, the column of its values in the order its tuples take with every value column written as codes; as codes, the column of its distinct values, in canonical JSON order, then a `Numbers` string, quotes included, of each tuple's code in that order. Each column as a table writes it (`[count, {…}]` where it does not tell its count), every string in it written in place, none from `strings`, and every value of a named table type it holds, at any depth, as its code among the relation's own distinct values of that type, in canonical JSON order.
- **Contexts.** A predicate's context is its term columns before its first value column. Where two or more of a graph's §8 relations with a value column have one context signature, its contexts, distinct and sorted, are written once in the graph's `contexts`, and each of those relations writes `[i, …]`, *i* the list's index, with its context as the position in that list. Lists are in the order of their first relation's key.

### Positions

A column may hold a term's position in a universe instead of its number: its index in the universe, sorted by number. It states nothing beyond the tuples it expands to.

- **Universes.** Each is fixed by `define` and the graph's §1 facts:
  - *R*(*g*): the dependencies group *g* reaches (§1 Reading a group);
  - *M*(*w*, *k*): the dependencies the groups of the graph's `group` facts for workspace *w* and key *k* reach;
  - *P*: the `package` words of the dependencies the graph reaches: what its `group` facts' groups reach, and its `unreached` facts' dependencies and what they reach, read with no replacements.
- **The positional column** of a context signature, at most one: the first `dependency` column right after a `group` column, ranging over *R* of that group; else, where the signature starts `(workspace, word, dependency, …)`, its third column, over *M* of the first two; else, where it starts with a `word`, that column, over *P*.
- **Where.** A §8 relation written without a contexts list, by its own context, and a contexts list, by its signature, may write positions; `define` and §1's relations never do. A writer writes positions only where every term of the column is in its universe and that is shorter; else, and on a tie, numbers. Positions keep the tuple order.

## 3a. Macrograph

> This section predates the fact model (§1).

A macrograph is a view of a document for people to read: examples, test expectations, debugging. It is much larger than the micrograph, and reads back to it.

- **In place:** every node but a dependency is written where an edge leads to it, so a node two edges lead to is written twice. A member is written in its workspace's `members`, and named by its key where the workspace's `root` or a module dependency names it.
- **Numbered:** dependencies are not. Each workspace lists the dependencies it reaches, and edges to them are indices into that list, earlier or later in it. So a dependency is written once per workspace, however many paths reach it.
- **Modules by key:** a module dependency names its member by key, which is distinct within the workspace (W3c).
- **Values on their subjects:** each overlay value (§8) is written on the object of its subject, under `overlays`, as read: each item and chunked list in full, wherever it occurs; a subject's claims of a single-valued overlay (§8 Claims), under `claims`. A producer package's values are on a package object of its producer, so its `id` is not written again.
- **Names by namespace:** a namespaced overlay is written in an object for its namespace, the name up to its first `.`: `cyclonedx.name` as `name` in `cyclonedx`. No overlay is named as the namespace of another; the writer refuses such a registry or document. A reader takes a key naming a built-in or declared overlay as that overlay and a namespace of their names as that namespace's object. It refuses any other key unless the host asks it to drop them (E8).
- **Declarations:** `declarations` lists the document's declarations (§8) in block order, each its record without `type`, `uses` as indices into the list. A declared overlay's key is its name, or `name#i`, *i* its declaration's index, where its name is a built-in's or another declared overlay's with values.

```ebnf
Macrograph         ::= { spec: "micro-sbom", encoding: "macrograph", version: 1,
                         declarations?: [MacroDeclaration+],
                         producers: [MacroProducer*],
                         packages?: [MacroPackageValues+] }   -- `package` subjects
MacroProducer      ::= { tool: String, source?: Path, run?: String,
                         workspaces: [MacroWorkspace+], MacroValues }
MacroWorkspace     ::= { root: String, members: [MacroMember+],
                         dependencies?: [MacroDependency+], unreached?: [Index+],
                         MacroValues }
MacroMember        ::= { key: String, package?: MacroPackage,
                         dependencyGroups?: [MacroDependencyGroup+], MacroValues,
                         dependencies?: [MacroDependencyValues+] }
                                                      -- `memberDependency` subjects
MacroDependencyGroup
                   ::= { name: String, Listed?, direct?: [Index+],
                         replacements?: [MacroReplacement+], MacroValues,
                         uses?: [MacroDependencyValues+] }    -- `use` subjects
MacroReplacement   ::= { from: Index, to: Index }
MacroDependency    ::= MacroMemberDependency | MacroPackageDependency
MacroMemberDependency
                   ::= { member: String, Listed?, dependsOn?: [Index+] }
                                                      -- a module, by its key
MacroPackageDependency
                   ::= { package: MacroPackage, Listed?, dependsOn?: [Index+] }
MacroPackage       ::= { id: String, MacroValues }   -- `producerPackage` subjects
MacroPackageValues ::= { package: { id: String }, MacroValues }   -- one at least
MacroDependencyValues
                   ::= { dependency: Index, MacroValues }         -- one at least
MacroValues        ::= overlays?: MacroOverlays, claims?: MacroOverlays
MacroDeclaration   ::= Json   -- a Declaration (§8) without `type`, `uses` as [Index+]
                              -- into `declarations`
MacroOverlays      ::= Json   -- an object: each overlay the subject has a value of, by key,
                              -- a namespaced one in its namespace's object; under
                              -- `claims`, each value the list of the subject's claims
Index              ::= Nat    -- a position in the enclosing workspace's dependencies
```

- **Header.** `spec` and `version` are the micrograph's.
- **A workspace's dependencies** are those its members' groups reach through `direct` and their replacements' `from` and `to`, and its `unreached`, then everything their `dependsOn` reach, in the dependency block's order (§6). A dependency two workspaces reach is written in each.
- **Order.** Producers are in block order and a producer's `workspaces` ascending; ordered lists keep their order. `dependsOn` and `unreached` are ascending, and `replacements` are by `from`.
- **Subjects.** A producer, workspace, member or group has its values on its own object. A use is listed in its group's `uses`, and a member dependency in its member's `dependencies`, by its dependency's index, ascending. A producer package has its values on its producer's first object of the package: through the producer's `workspaces` in order, each workspace's members' `package`, then its `dependencies`, each in order. A package is listed in the top-level `packages`, in the order of the package block, its `package` with no values. Only subjects with a value are listed.
- **Values.** A repeatable overlay's value is the list of its values, sorted by their canonical JSON (§6). A single-valued overlay of which a subject has several claims is under `claims`, not `overlays`, as the list of those claims, sorted likewise. `overlays` and every value in it have their object members in code-unit order, whatever order the writer gave them in.
- **Writing.** `exportMicroSBOM`, with encoding `macrograph`, writes the macrograph of a loaded overlay set (`MicroSBOMOverlays`): of what a builder recorded without writing the micrograph, or of a micrograph a reader loaded. It refuses a value of a subject the document does not have, as the document's writer does. It writes JSON, each object and list on one line where that fits in 80 columns, and the rest of an object's members in the grammar's order. It streams: of the text, it holds only the chunk and the line it writes. `microSBOMMacrograph` gives the macrograph as an object, and `macrographText` lays that out the same way.
- **Reading.** `importMicroSBOM` reads a micrograph, an object with no `encoding`, or a macrograph, one whose `encoding` is `macrograph`, into a loaded overlay set. A macrograph reads back to the micrograph it was written from. Its layout and member order are free. It refuses members, overlay names and declarations it does not know, as it cannot hold them; it drops the members and overlay names if the host asks (E8). It skips values of overlays writers leave out, and refuses what the micrograph's reader refuses, and text that is not I-JSON (§3). It refuses a macrograph that is not the one its graph writes, up to the order of its records: one listing a dependency or value twice, or out of the orders above in anything but the order of `producers`, of a workspace's `dependencies` and of `packages`. Once it drops members, entries that differ only in them are one, and it does not check this. It takes the text whole or in pieces; given pieces, it holds only the piece it reads once the text names its encoding.

## 4. Well-formedness

- **W0.** The document is a JSON object whose `spec` is `micro-sbom`.
- **W1.** Every number is in range: a `Nat`, numeral and `natural` below 2^128, a word index below `words`' length, a string index below `strings`', a code below its table's item count, a context position below its list's length, a position below its universe's size.
- **W2.** Every relation's text is in its form: `Numbers` of whole tuples, one entry per value column, values of their types (§8), positions only where §3 Positions allows them. Every declaration's `columns` hold no term sort or union after a value type (§8 Signature).
- **W13.** Every workspace's dependencies are in lockfile form (§5). The builder writes it; a check reports a break; no reader refuses one.
- **Canonical form.** A writer writes canonical form (§6); a reader takes any order and repeats and refuses no document for them.

## 5. Identity and sharing

**One rule:** two dependency or group nodes are one node when they have equal identifying facts: the same words through `package`, `module` and `name`, and edges through `dependsOn`, `direct` and `replaced` to the same nodes.

- Computed by partition refinement over `define`, the coarsest such equivalence; a node whose edges lead back to it is no exception.
- Edges compare as sets. A node's identifying facts are all of them: a node is what `define` says of it, and no more.
- `unresolved` and `incomplete` are identifying; locations and every other declared predicate are not.
- This rule is part of MicroSBOM's meaning; changing it is a new version (§9).

**Lockfile form.** How a workspace's groups' trees are stated, so that a difference deep in one group's tree is stated once, not by a copy of every dependency above it. A workspace's groups are its `group` facts, a reading's children its `dependsOn` facts, a group's replacements its `replaced` facts.
- **Reading a tree.** A group's tree starts at its `direct` dependencies and follows `dependsOn`, where an edge to a `from` of one of the group's `replaced` facts goes to its `to`. A module dependency is read as a package dependency is: through its `dependsOn`, never its `module` key. A workspace's `unreached` are read with no replacements. A dependency a member declares (`declaredAt`, §8) is read through each of its member's groups that reach it, whatever they read below it, or as unreached when none does.
- **Exact edges.** A group's tree reaches a package or member *twice* when it reaches it with two different trees, each written out in full. In that group the edges to it are exact. Every edge of a workspace's `unreached` dependencies, which no group reads, is exact. Both follow from the trees alone.
- **Readings.** A group reads each dependency its tree reaches as a reading: its package or member, whether it is unresolved or incomplete, and for each edge the package or member it leads to, or, for an exact edge, the reading it leads to. Alike readings are one reading, by §5's one rule.
- **The usual dependency.** Of the readings of one package or member that a workspace's groups have, the usual one is the one most of those groups have. Two readings that stand for one dependency still count apart. A tie goes to the reading that sorts first: by its children's packages and members (packages before members, a package by its id in code-unit order, a member by its key), a resolved reading before an unresolved one, and that before an incomplete one, then by its edges as §6 ranks dependencies, an edge to a package or member before any exact edge, and an exact edge by the rank of its reading. No choice depends on another, so all are made at once.
- **Edges.** Each reading stands for a dependency: an edge to a package or member points at its usual dependency, and an exact edge at the dependency its reading stands for. §5's one rule then makes alike dependencies one, so a dependency is what it brings in, whatever lies below.
- **Replacements.** A group has one `replaced` fact for each package or member its tree reaches through an edge to a usual dependency it does not use: from that usual dependency to the one it uses. It has none for a package or member its tree reaches as two different dependencies.
- **Unreached.** A workspace states as `unreached` every dependency its members record, unless a group of the workspace reads it with no replacement in its tree, and every dependency a member declares that no group of that member reaches.
- **The usual dependency is per workspace**, so lockfile form never depends on another workspace, and composition (§6) keeps it.

## 6. Composition

To combine documents D₁ … Dₙ:
1. Take the union of their `define` facts and of their graphs. Two graphs are one only when equal.
2. Apply §5 to the union, and rewrite every fact through the nodes merged.

So composition is associative, commutative and idempotent.

**Canonical form.** A document's bytes depend only on its facts.
- **Words and strings:** distinct, in code-unit order.
- **Implied facts:** an `incomplete` node's `unresolved` fact is not written.
- **Dependencies:** the first round ranks each by its `package` words, then its `module` words, in code-unit order, then whether it is `unresolved`, then `incomplete`, false first; later rounds keep the order and split a class by its `dependsOn` children's ranks, sorted, a shorter list first where one is a prefix of the other, until nothing splits. The rank is the number.
- **Groups:** by their `name` words, then their `direct` dependencies' numbers, sorted, then their `replaced` pairs, sorted, then whether `unresolved`, then `incomplete`.
- **Workspaces:** within their graph, numbered only where a fact names them, by the graph's facts that name them, predicates by name, then by columns and the named types they use, in canonical JSON.
- **Declarations:** in rounds, each the declarations not yet written whose `uses` all are, by canonical JSON.
- **Tables:** by level, 0 where a table's type holds no named table type, else one more than the highest level of those it holds, then by key in code-unit order; each table's items distinct, by canonical JSON in code-unit order.
- **Graphs:** by their canonical text, in code-unit order.
- **Relations:** each tuple as §3 orders and writes them. Members of the document in §3's order; of `define` by key in code-unit order; of a graph as §3 orders them; of a table in key order; none with whitespace.
- **Canonical JSON** is JSON with object members sorted by name in code-unit order, members with no value left out, no whitespace, and numbers and strings each in one fixed spelling, the one `canonicalJson` writes. Readers need not check the spelling.

- **Unordered digest.** Given which lists of a JSON value have no order, a list's or object's digest is the SHA-256 (FIPS 180-4), in lowercase hex, of its canonical JSON, with each list or object it holds written as that one's digest, a string; each unordered list's elements sorted by their text so written, in code-unit order; and a member holding an empty unordered list left out. So values equal but for those lists' order, and for such a list being empty or absent, have one digest (`unorderedDigest`).

**Cutting** a dependency set out of a workspace writes a new document without the facts the cut removes, the workspace written again in lockfile form; facts of declared predicates naming a removed node are not written, those naming its counterpart, the new dependency whose reading is alike to its old one with the cut left out, are rewritten to it.

**What composition does not do:** anything beyond identity.

## 7. Projections

> This section predates the fact model (§1).

An assembler reads the graph from its producers and owns its format's joins and calculations. `projectSBOMs` (`src/projection/sbom-projection.ts`) projects each workspace by these rules, and the package's exporters (§8) write its projection.

- **Records.** A flat SBOM of a workspace has one record per package and per member that is no package: its members, and what its groups' trees (§5) and its `unreached` reach. A member that is a package is its package's record.
- **Dependencies.** A record's dependencies are the union over the workspace's readings of it: a member's groups' `direct`, and each reached dependency's `dependsOn`, by package or member. Groups, replacements and exact edges collapse into the union.
- **Completeness.** Each reading of a record, and each group of a member, adds what it lists to the union, and its flags (§1) to the record's completeness:
  - complete, with no unresolved reading or group;
  - incomplete, when an incomplete one lists all of the union: more than it lists exist, and none of the union can be them;
  - otherwise unknown. More than an incomplete reading lists exist, but another reading may list them.
- **Groups.** Whether a dependency is direct follows from the groups' `direct`. Whether it is for development, or anything else a host states of groups, follows from that host's overlays, never from a group's name.
- **Producers.** What several producers state of one package stays apart, as producer-package subjects (§8); the assembler joins them by its format's rules.
- **Files.** A record lists the `file` of its member's `definedAt` and of its dependencies' `writtenAt`.
- **One record per package**, not per dependency: a flat graph cannot carry a group's replacement without a copy of every dependency above it.
- **Refused:** a module dependency on a member outside its workspace (W3b), as `MicroSBOMRecordError`.
- **Cost.** The trees are walked under `treeBudget` or `meter`, as loading does (§8); past it, `GraphBudgetError`.

## 8. Declared predicates

The spec declares the predicates of §1 and the built-ins below; a host declares the rest in the document's `declarations`. A built-in is not declared in a document.

- **Signature.** A declaration's `columns` are its sorts: term sorts, unions of term sorts, then value types (Types). `uses` lists the named-type declarations its `ref`s name. A name has no `/` or `#`.
- **Context in columns.** Where a fact varies with its occurrence, the declaration takes the columns that place it: a member's fact `(workspace, key: word, …)`, a member's dependency's `(workspace, key: word, dependency, …)`, a group's use `(workspace, key: word, group, dependency, …)`, a package as a producer states it `(package: word, …)`.
- **Many values** are many facts. Nothing is repeatable or single-valued: a subject given two values has two facts, and readers give both.

### Built-ins

| Predicate | Columns | Value |
|---|---|---|
| `generatedBy` | (generatedBy) | `{ name, version? }`: the program that stated the graph's facts |
| `environment` | (workspace, map of string) | toolchain name to version |
| `definedAt` | (workspace, key: word, location) | a file that defines the member, or a region of it |
| `declaredAt` | (workspace, key: word, dependency, location) | where the member declares or constrains the dependency |
| `writtenAt` | (workspace, key: word, dependency, location) | where the package manager writes the dependency for the member |

- **`location`** is `{ file: string, start?: natural, end?: natural, text?: string }`: the whole file, or the region from `start` to `end`, in a unit the producer states. `text` is that file's or region's text, exactly as the producer read it.
- CycloneDX and SPDX built-ins keep their names and value types, with `producerPackage` subjects as `(package: word, …)` and producer subjects as `(…)`. A host's statements about packages are a graph of the host's own, stating its `generatedBy`.
- **Names.** A declared predicate's or named type's name is not empty and holds no `/` or `#`. A host names its predicates in a namespace of its own (`example.source`).

### Types

`string`, `hex` (lowercase hex digits, two to a byte, at least one byte, and `bytes` bytes where given), `natural` (an integer ≥ 0 and below 2^128), `true`, `null`, `boolean`, an `enum` of strings, `json` (any JSON, written in place), a `list`, a `map` from strings, each with at least `minItems` elements or entries where given, an `object` of named members, a `union` of two or more named alternatives, or a named type by `ref`. A union lists its alternatives in code-unit order. A named type does not hold itself.

### Value codes and tables

- **Table types:** `object`, `list`, `map`, `union`, `json`, `hex`, and `string` as a fact's column. A table-type value written as a code is its item number in its table: the named type's (`TableKey` its name, or `name#i` where several named types share the name, *i* its place among them, built-in types first, then in declaration order) or, for an anonymous type, the predicate's (`TableKey` its key then `/`, then the column's index where the predicate has several value columns).
- **Numbers** are exact: an integer is the integer written; other numbers as binary64.
- **Scalars:** `natural` as itself, `boolean` as 0 or 1, `enum` as its index in the declared values.
- **Columns** (a table's items, or a column in place), by type:
  - `string`: `Numbers` of `strings` indices where every string is there, else `[(String | Nat)*]`, a `Nat` an index into `strings`;
  - `natural`, `boolean`, `enum`: `Numbers`; `true`, `null`: `""`;
  - `hex`: `[String*]`, each the padded base64 of its bytes (RFC 4648, section 4); `json`: `[Json*]`;
  - `object`: `{ member: Column }` for each required member, `[Presence, Column]` for each optional one, `Presence` `""` where every item has it, else `Numbers` of the gaps between the items that do; a member no item has is left out. A table or column in place whose items have no member that every one holds and whose column tells the count is `[count, { … }]`; every column tells its count but a `true` or `null` one and an object one with no such member;
  - `list`: `[Numbers of lengths, Column of the elements]`; `map`: `[lengths, keys as a string column, Column of the values]`, entries in key order;
  - `union`: `[Numbers of alternative indices, { alternative: Column }]`, each value at the first alternative, in code-unit order, that accepts it;
  - a `ref` to a table type: `Numbers` of item numbers in its table; to another type, that type's column.
- Values are terms: equal values are one item, wherever they are held.

### Socket overlays

> This section predates the fact model (§1).

The overlays Socket's tools exchange, in their own registry (`SOCKET_OVERLAYS`, `src/socket/socket-overlays.ts`). A host registers them beside MicroSBOM's own, and documents declare them (Registry). MicroSBOM's core does not depend on them.

| Overlay | Subject | Repeatable | Value |
|---|---|---|---|
| `maven.scope` | use | no | the Maven scope the use was resolved in: one of `compile`, `provided`, `runtime`, `test`, `system` |
| `socket.dev` | use | no | `true`: the use is for development |
| `socket.tooling` | use | no | `true`: the use is for build tooling |
| `socket.unknown` | package | no | `true`: Socket has no data for the package, which may be private |

- `socket.dev` and `socket.tooling` are for producers with no native fact to state instead. A producer that has one, such as a Maven scope, states that.

### CycloneDX overlays

> This section predates the fact model (§1).

What a CycloneDX JSON BOM states beyond the core, in a registry of its own (`CYCLONEDX_OVERLAYS`, `src/cyclonedx/cyclonedx-overlays.ts`). `addCycloneDX` reads a BOM of CycloneDX 1.5, 1.6 or 1.7 as one producer; `writeCycloneDX` writes that producer back; `exportCycloneDX` writes any producer. MicroSBOM's core does not depend on them.

| Overlay | Subject | Repeatable | Value |
|---|---|---|---|
| `cyclonedx.bom` | producer | no | the BOM's members but `components`, with `metadata` but its `component`, and `dependencies` but components' entries |
| `cyclonedx.<member>` | producerPackage | no | the component's member of that name; one overlay for each member the schemas define but `bom-ref` and `components`, and no `purl` equal to the bom-ref |
| `cyclonedx.purlIsRef` | producerPackage | no | `true`: the component's `purl` is its bom-ref, character for character |
| `cyclonedx.parent` | producerPackage | no | the bom-ref of the component whose `components` lists it |
| `cyclonedx.dependencies` | producerPackage | no | its dependencies entries without `ref`, each `dependsOn` sorted, in canonical JSON order, unless the graph states them (below) |

- **Producer.** Tool `cyclonedx`, the source the host gives, and `run` the BOM's unordered digest (§6), with the lists **Equivalence** leaves unordered. So equivalent BOMs read with one source are one producer, and any other BOM another. Its one workspace has one member, `metadata.component`, keyed by its bom-ref. `metadata.component` is optional; without it the member is keyed `''`, which no bom-ref is ("minLength": 1), with no package and one group, `unresolved`, listing none.
- **Packages.** Every component, `metadata.component` and nested ones included, is a package whose `id` is its bom-ref, which the schema makes unique within a BOM. Nesting is "not a dependency tree", so it is `cyclonedx.parent`, not an edge. A bom-ref is unique in its BOM only, so packages of two BOMs that use one bom-ref are one package.
- **Dependencies.** An entry states that its `ref` depends on each of its `dependsOn` ("The bom-ref identifiers of the components or services that are dependencies of this dependency object"), so a component lists every component its entries name, however many entries it has. It is a dependency for each completeness a composition states of it (below), one reading each, or once, as below, where none does; every dependency on the component lists each reading. A service is no package: its entries stay in `cyclonedx.bom`, and a service a component's entry names is no edge. A component that depends on `metadata.component` has a module dependency on the member for each of the member's groups, listing what that group lists, with its marks.
- **Completeness.** A composition that lists a component in `dependencies` states its aggregate of that component's dependencies ("References do not cascade to transitive dependencies"):
  - `complete`: unmarked, entry or none. "No further relationships … are known to exist."
  - `incomplete` and each `incomplete_*`: `unresolved` and `incomplete`. Each is "The relationship is incomplete."; which parties' relationships it represents stays in `cyclonedx.bom`.
  - `unknown`: `unresolved`. "The relationship may be complete or incomplete."
  - `not_specified`, or no composition: unmarked with an entry; `unresolved` without, as the schema says a component the graph does not represent "may have unknown dependencies".
  - `assemblies` state nesting, not dependencies, so they mark nothing.
- **The member's groups.** `metadata.component`'s readings are the member's groups, `dependencies`, then `dependencies.2`, `dependencies.3`, … in order of their marks, then of the ids they list. Components the groups do not reach are the workspace's `unreached`.
- **Stated by the graph.** A component has no `cyclonedx.dependencies` when its entries are those its readings give: one listing what it lists, if any, or an empty one where no composition states it and it is unmarked, with no `provides`.
- **Values.** Members are kept as the BOM gives them. A `purl` equal to the bom-ref is `cyclonedx.purlIsRef`, never `cyclonedx.purl`, so it is written once, as the package's `id`; `writeCycloneDX` writes it back, and writes the first claim of the two (§8 Claims) where the component also has another `cyclonedx.purl`. A member's value type is its type in the 1.5–1.7 JSON schemas (`CycloneDX/specification` tags `1.5.1`, `1.6.2`, `1.7.2`) taken together: every version's members and enum values, required where every version defining them requires them. A member whose type needs one §8 lacks, a number, an integer that may be negative, an object open to any member or a component within it, is `json`, and so is a choice of forms. A hash's `content` is the union of `hex` and `string`: lowercase hex digits are written as their bytes, any other content as given. The reader checks what the core reads and the value types the registry declares, not the rest of the schema, such as string patterns.
- **Refused**, by a `CycloneDXError` naming the rule: a document that is not a CycloneDX 1.5–1.7 JSON BOM, or not I-JSON or nested past `GRAPH_MAX_DEPTH` (§3); a member that would nest an overlay value past `GRAPH_MAX_VALUE_DEPTH` (O3); a component without a bom-ref, which the core could not name; a bom-ref that a component or service shares with another object ("Every bom-ref must be unique within the BOM"); a component member no schema defines; a dependencies entry or `dependsOn` naming no component or service of the BOM, which the schema's `refLinkType` names "in the same BOM document"; an aggregate the schemas do not define; a composition's `dependencies` naming a bom-ref no object of the BOM has, BOM-links aside; a signed BOM, or a signed component with a `components` member, as a JSF signature covers the order of their arrays (RFC 8785, section 3.2.3), which the writer does not keep.
- **Equivalence** (`cycloneDXDifference`). Two BOMs are equivalent when they are equal as JSON values but for the order of `components` (top-level, `metadata.component`'s and each component's), of `dependencies` and of each entry's `dependsOn`, and for any of those lists being empty or absent. The schema gives those lists unique items and no order, and an empty `dependsOn` states no dependencies, as an absent one does. Every other list keeps its order. A BOM `writeCycloneDX` writes is equivalent to the one read; it lists components and their entries by bom-ref, then services' entries in canonical JSON order, and leaves those lists out when empty. It writes a component's `cyclonedx.dependencies`, else the entries its readings give, and the first claim of a member of several (§8 Claims). It refuses a graph its entries, services' entries and compositions would not read back as, and a BOM that would nest past `GRAPH_MAX_DEPTH`.

#### Export

`exportCycloneDX` writes a producer `addCycloneDX` read as `writeCycloneDX` does. Any other producer gives one CycloneDX 1.6 BOM per workspace, its projection (§7). 1.7 changes only the wording of what it writes. Wording quoted is the 1.6 JSON schema's (`bom-1.6.schema.json`, CycloneDX specification tag 1.6.2).

| MicroSBOM | CycloneDX | Schema |
|---|---|---|
| workspace | one BOM | `metadata.component`: "The component that the BOM describes" |
| root member | `metadata.component` | |
| root member keyed `''`, with no package, listing none, its dependencies unknown (§7), and that no record lists | no `metadata.component` | as `addCycloneDX` reads a BOM without one |
| other member, package | a component in `components` | |
| package `id`; member's package's `id`, or its key | `bom-ref` | as `addCycloneDX` reads it |
| host's `package` or `member` function | the component's other members; `type` and `name` required | "required": ["type", "name"] |
| a record's dependencies (§7) | its `dependencies` entry's `dependsOn` | |
| a record whose readings are all unresolved and list none | no entry | "Components or services that are not represented in the dependency graph may have unknown dependencies." |
| complete, unknown, incomplete dependencies (§7) | `compositions` of `aggregate` `complete`, `unknown`, `incomplete`, by ref in `dependencies` | "No further relationships … are known to exist"; "may be complete or incomplete"; "Additional relationships exist"; "It is recommended to leverage compositions to indicate unknown dependency graphs." |
| `producer` | `metadata.tools.components`, one per claim, `type` `application` | "The tool(s) used in the creation, enrichment, and validation of the BOM"; "classify as application if no more specific appropriate classification is available or cannot be determined" |
| a record's files (§7) | the component's `evidence.occurrences`, `location` | "The location or path to where the component was found." |

- **Lost:** groups and their names; which reading of a package a dependency lists; a member's claims but the first (§8 Claims); replacements and exact edges; non-root members' membership; a member's key where it has a package; producer `tool`, `source` and `run`; `environment`; `declarations`, which say where a dependency is declared or constrained, not where the component is; a `Location`'s region, in a unit only the producer states, and its `text`; host overlays, but through the host's functions.
- **Scope** is written only by the host's functions. Without one, "'required' scope SHOULD be assumed by the consumer".
- **Refused,** by a `CycloneDXError`: `invalidRef`, an id or key that is empty or starts with `urn:cdx:` (a bom-ref has "minLength": 1 and "SHOULD not start with the BOM-Link intro 'urn:cdx:'"); `duplicateBomRef`, a member's key that is a package's `id` in its workspace.
- **Read back.** `addCycloneDX` reads the BOM as its root member, one package per component, and a dependency per component with its entry's `dependsOn` and the completeness its composition states.

### SPDX overlays

> This section predates the fact model (§1).

What an SPDX 2.3 JSON document states beyond the core (`SPDX_OVERLAYS`, `src/spdx/spdx-overlays.ts`). `addSPDX` reads one as a producer; `writeSPDX` writes it back; `exportSPDX` writes any producer.

| Overlay | Subject | Repeatable | Value |
|---|---|---|---|
| `spdx.document` | producer | no | the document's members but `packages` and `relationships` |
| `spdx.relationships` | producer | no | the relationships that state no package's dependencies |
| `spdx.<member>` | producerPackage | no | the package's member of that name; one overlay for each member the schema defines but `SPDXID` |
| `spdx.dependencies` | producerPackage | no | the relationships stating the package's dependencies, unless the graph states them (below) |

- **Producer.** Tool `spdx`, the host's source, and `run` the document's unordered digest (§6), with every list unordered (**Equivalence**). One workspace, one member: the package `DESCRIBES`, `DESCRIBED_BY` or `documentDescribes` names, keyed by its `id`. `DESCRIBES` is "mandatory if more than one package or set of files (not in a package) is present" (11.1, Table 68), so a document may describe no package, or several; then the member is the document, keyed by its URI, `documentNamespace#SPDXRef-DOCUMENT`, with no package and one group listing none, and every package is `unreached`. What it describes stays in `spdx.relationships` and `spdx.document`.
- **Packages.** `id` is `documentNamespace#SPDXID`, the element's URI (SPDX 2.3, 6.5).
- **Dependencies.** The relationships stated are the graph. For a package A, `A DEPENDS_ON B` and `B DEPENDENCY_OF A`, `BUILD_`, `DEV_`, `OPTIONAL_`, `PROVIDED_`, `TEST_` or `RUNTIME_DEPENDENCY_OF A` are an edge A → B. `A DEPENDS_ON NOASSERTION` makes A `unresolved`, beside any edges: "there could be some, but the author is not asserting one way or another" (11.1.1). SPDX 2.3 has no way to state that more exist, so no reading is `incomplete`. `A DEPENDS_ON NONE`, or no relationship, gives no edges. `NONE` beside edges or `NOASSERTION` gives A a second reading, empty and unmarked, as the document states both. Other types, `HAS_PREREQUISITE` and the links included, dependencies of elements that are not packages, and dependencies on files, snippets, the document or an element of another document (`DocumentRef-`), are not edges; the latter stay in `spdx.dependencies`. So a missing path means the document states none: "If no relationship of a particular type is specified, then the document author is not presumed to be asserting whether or not there are relationships of that type" (11.1.1).
- **The member's groups.** One per reading of the root, `dependencies`, then `dependencies.2`, in order of their marks, then of the ids they list: the reading's edges, `unresolved` when it is. A package that depends on the root has a module dependency on the member for each group, listing what that group lists, with its mark. Packages the groups do not reach are `unreached`.
- **Stated by the graph.** A package has no `spdx.dependencies` when its relationships are exactly one `A DEPENDS_ON B` for each package B its dependency lists, one `A DEPENDS_ON NOASSERTION` where a reading is `unresolved`, and one `A DEPENDS_ON NONE` where an empty, unmarked reading is beside another, each with only those three members. `writeSPDX` writes those for a package with no `spdx.dependencies`.
- **Values.** `filesAnalyzed` a boolean, `primaryPackagePurpose` the schema's enum, `attributionTexts`, `hasFiles` and `licenseInfoFromFiles` lists of strings, `annotations`, `checksums`, `externalRefs` and `packageVerificationCode` any JSON value, every other member a string.
- **Refused**, by an `SPDXError` naming the rule: not SPDX 2.3 JSON, or not I-JSON or nested past `GRAPH_MAX_DEPTH` (§3); a member that would nest an overlay value past `GRAPH_MAX_VALUE_DEPTH` (O3); `NONE` or `NOASSERTION` as an `spdxElementId`, which 11.1.1 allows only on the right; a member the schema does not define on the document, a package or a relationship; a package with no `name` or `downloadLocation`, which the schema requires, or a member not of the type **Values** gives it; two elements with one SPDXID; a dependency, the document's `DESCRIBES` or `DESCRIBED_BY`, or `documentDescribes` naming an `SPDXID` no element of the document has, `NONE`, `NOASSERTION` and `DocumentRef-` ids (6.6) aside; other relationships are kept as stated. `writeSPDX` writes an `incomplete` reading as `unresolved`, and the first claim of a member of several (§8 Claims); it refuses a graph its overlays would not read back as.
- **Equivalence** (`spdxDifference`). Equal as JSON values but for the order of every list, and an empty list being absent. Translation to RDF must be lossless (4.4) and an RDF graph is a set of triples (RDF 1.1 Concepts, 3); the ontology's JSON-LD context makes each list a `@set`. Repeats count. The reader stores lists in one canonical order, so equivalent documents read alike.

#### Export

`exportSPDX` writes a producer `addSPDX` read as `writeSPDX` does. Any other producer gives one SPDX 2.3 document per workspace, its projection (§7). Sections cited are SPDX 2.3's (`spdx/spdx-spec` tag `v2.3.1`).

| MicroSBOM | SPDX 2.3 | Spec |
|---|---|---|
| workspace | one document | |
| root member | the package `SPDXRef-DOCUMENT DESCRIBES` | 11.1: "Is to be used when SPDXRef-DOCUMENT describes SPDXRef-A." |
| other member, package | a package | |
| — | `spdxVersion` `SPDX-2.3`, `dataLicense` `CC0-1.0`, `SPDXID` `SPDXRef-DOCUMENT` | 6.1–6.3 fix them |
| host's `document` function | `name`, `documentNamespace`, `creationInfo` | required (6.4, 6.5, 6.8, 6.9) |
| host's `package` or `member` function | `SPDXID`, `name` and other package members, none about files | required (7.1, 7.2) |
| no `downloadLocation` from the host | `NOASSERTION` | 7.7: "the SPDX Document creator has made no attempt to determine this field" |
| — | `filesAnalyzed` `false` | 7.8: "If `false`, indicates packages that represent metadata or URI references to a project, product, artifact, distribution or a component. If `false`, the package shall not contain any files." |
| a record's dependencies (§7) | `A DEPENDS_ON B` | 11.1: "Is to be used when SPDXRef-A depends on SPDXRef-B." |
| complete and empty | `A DEPENDS_ON NONE` | 11.1: "`NONE` can be used to indicate that an SPDX element … has no other elements connected by some relationship to it." |
| unknown, incomplete (§7) | `A DEPENDS_ON NOASSERTION`, beside the known | 11.1: "the author is not asserting whether there are other SPDX elements … connected by relationships or not" |
| `producer` with a `version` | a creator `Tool: name-version`, one per claim | 6.8: "If multiple participants or tools were involved, use multiple instances of this field."; "`Tool: toolidentifier-version`" |

- **Lost:** that more dependencies exist, not only may: `NOASSERTION` states the latter; which reading of a package a dependency lists; a member's claims but the first (§8 Claims); that a non-empty record's dependencies are complete: "If some relationships of a particular type are specified, then the document author is not presumed to be asserting whether there are more possible relationships of that type" (11.1); groups, replacements and exact edges; non-root members' membership; package ids and member keys, but through the host's `SPDXID` and `name`; a `producer` without `version`; producer `tool`, `source` and `run`; `environment`; `definedAt`, `declarations` and `writtenAt`, as a package has no location and a file needs a SHA1 checksum (8.4).
- **Scopes:** `DEPENDS_ON` only; a group's name states no scope (§7).
- **Refused,** by an `SPDXError`: `malformed`, an `SPDXID` that is not `SPDXRef-` and letters, numbers, `.` or `-` (7.2), or a namespace with no scheme or with a `#` (6.5); `duplicateSpdxId`, two packages with one `SPDXID`, or one with `SPDXRef-DOCUMENT`.
- **Read back.** `addSPDX` reads the document as its root member and one package per package, `id` `documentNamespace#SPDXID`, with the `DEPENDS_ON` edges; `NOASSERTION` reads as `unresolved`, beside them, and `NONE` as a complete empty reading.

## 9. Versions and extension

- **E1.** A new predicate is a declaration; no new version.
- **E3. Readers are lenient.** A reader skips a relation whose predicate it does not know and a member it does not know; it refuses neither.
- **E4.** A change to a spec predicate's signature, to §5, or to §3's encoding is a new `version`. A change to a declared predicate's columns is a new name.
- **E8.** A rewrite keeps what a reader skipped, or drops it where the host asks and gives the list of what it dropped.

## 10. Example

A Maven reactor: modules `a` and `b` share a parent. `a` uses guava at compile scope, which uses failureaccess 1.0.2, and declares guava in `a/pom.xml`. `b` depends on module `a` and on jimfs, which uses guava, and `b` manages failureaccess to 1.0.1. The facts it states are listed below the document.

```json
{"spec":"micro-sbom","version":1,
 "w":["main","maven","org.example:a","org.example:b","org.example:parent","pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar","pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar","pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar","pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar","pkg:maven/org.example/a@1.0","pom.xml","test"],
 "s":["a/pom.xml"],
 "f":{"d":"03114124","i":"00110544","m":"02","n":"01100b","p":"1.456778","r":"043"},
 "g":[{"t":"1","s":"a","m":"000211","r":"04","p":"029","g":"000201110",
       "declaredAt":["024",{"end":["","Z1"],"file":"0","start":["","Uc"]}],
       "definedAt":["000211",{"file":[0,"b/pom.xml","pom.xml"]}],
       "environment":["0",["2",["java","maven"],["21.0.3","3.9.9"]]],
       "generatedBy":["",{"name":["example-tool"],"version":["",["1.0.0"]]}]}]}
```

```
define package(1, …failureaccess@1.0.1)  package(2, …failureaccess@1.0.2)  package(3, …guava@33.0.0-jre)
       package(4, …guava@33.0.0-jre)     package(5, …jimfs@1.3.0)          module(0, org.example:a)
       dependsOn(0, 4)  dependsOn(3, 1)  dependsOn(4, 2)  dependsOn(5, 4)
       name(0, main)  name(1, main)  name(2, test)
       direct(0, 0)  direct(0, 5)  direct(1, 4)  direct(2, 4)  replaced(0, 4, 3)
graph  tool(maven)  source(pom.xml)  generatedBy({name: example-tool, version: 1.0.0})
       root(0, org.example:parent)  member(0, org.example:a)  member(0, org.example:b)  member(0, org.example:parent)
       memberPackage(0, org.example:a, pkg:maven/org.example/a@1.0)
       group(0, org.example:a, 1)  group(0, org.example:a, 2)  group(0, org.example:b, 0)
       environment(0, {java: 21.0.3, maven: 3.9.9})
       definedAt(0, org.example:a, {file: a/pom.xml})  definedAt(0, org.example:b, {file: b/pom.xml})
       definedAt(0, org.example:parent, {file: pom.xml})
       declaredAt(0, org.example:a, 4, {file: a/pom.xml, start: 812, end: 961})
```

- Dependencies and groups are numbered apart: group 0 is `b`'s `main`, which replaces guava 4 with guava 3, on failureaccess 1.0.1, for jimfs and module `a` alike: Maven's dependency management "takes precedence over dependency mediation for transitive dependencies", and test scope "is not transitive", so what only `a`'s `test` group used is not brought in ([Introduction to the Dependency Mechanism](https://maven.apache.org/guides/introduction/introduction-to-dependency-mechanism.html)).
- `a/pom.xml` occurs twice where written, so it is in `strings`, and `definedAt`'s `file` column names it by index.
