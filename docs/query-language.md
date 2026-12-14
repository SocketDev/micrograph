# micrograph query language

One query language over the facts of a micrograph. A query is a JSON tree (§2), compiled against a spec (§1), then run over one document. MicroSBOM (`docs/micro-sbom.md`, cited as RS) is the worked example.

## 0. Foundations

- **Patterns:** conjunctive queries over facts, as SPARQL 1.1 basic graph patterns (W3C Recommendation 2013, §18.1, §18.3) with named graphs (§13), and Datalog rule bodies (Abiteboul, Hull, Vianu, *Foundations of Databases*, 1995, ch. 4–5). A variable a test or `select` names is bound by a pattern (range-restricted; AHV ch. 5).
- **Sets:** relational algebra under set semantics (Codd, CACM 1970, §2.1; AHV ch. 4–5). A `match` is a set of rows: a row is in it once, however many ways the patterns give it.
- **Reachability:** walk and closure patterns and `paths` are regular path queries with non-counting `*`/`+`, as SPARQL 1.1 property paths (§9.4, §18.4). Polynomial by the product construction (Mendelzon, Wood, SIAM J. Comput. 1995, Lemma 1).
- **Fixpoints:** walk and closure patterns, `dependents`, `dependencies` and `introducedBy` are least fixpoints of positive Datalog (AHV Thm 12.3.4). Negation (`except`, and `dropped`'s difference of two searches) applies only to finished operands, so every query is stratified (AHV §15.2).
- **Removal:** the states a set dominates are those every path from the root states to them passes through it (Lengauer, Tarjan, ACM TOPLAS 1979, §1). The General Step they recount there finds them, the set contracted to one vertex: a search from the roots that avoids the set misses exactly them.
- **Depths:** breadth-first search reaches states in order of their distance from its start (Cormen, Leiserson, Rivest, Stein, *Introduction to Algorithms*, 3rd ed., 2009, §22.2). Several starts are one, a start before them all.
- **Dominators:** the immediate dominators form a tree in which a state's dominators are its proper ancestors (ibid. §1, Thm 1). Their §3 algorithm with §4's simple LINK and EVAL builds it in O(m log n) for n states and m edges.
- **Paths:** path modes and selectors from GQL and SQL/PGQ (Deutsch et al., SIGMOD 2022, §5, §5.1). An unbounded repetition needs a restrictor or a selector, and a selector partitions paths by their endpoints.
  - `within W` is a repeated path pattern whose `WHERE` holds in each iteration (ibid. §4.4), `[(a)->(b) WHERE a ∈ W]*`: every state of a path but its last is in `W`.
- **Tests:** filters as in JSONPath (RFC 9535, §2.3.5): `and`, `or`, `not` and an existence test. `==` or `<` between values of two types is false (§2.3.5.2.2), and a valid query raises no error as it runs (§2.1); an ill-typed one is refused before (§2.4), here against the declared column types (C7). `in` is SPARQL 1.1's `IN` (§17.4.1.9), but never empty. Logic is two-valued, unlike SPARQL's errors (§17.2): under C7, a value a test does not fit arises only in a union.
- **Counts:** the counting semiring ℕ (Green, Karvounarakis, Tannen, PODS 2007, §3).
  - Walk counts are infinite on cycles (ibid. §5, ℕ∞).
  - Counting simple paths is #P-complete (Valiant, SIAM J. Comput. 1979, Thm 1; Arenas, Conca, Pérez, WWW 2012, Thm 6.3).
  - So paths are *condensed* (§4.5): finite, and counted exactly by dynamic programming over the strongly connected components (Tarjan, SIAM J. Comput. 1972).
- **Grouping:** `countBy` is SPARQL 1.1's `GROUP BY` with `COUNT(DISTINCT …)` over the input's rows (§11.2, §18.5.1, §18.5.1.2). SPARQL groups solutions without a key under one error key (§18.5.1); `none` counts only the rows with no key at all, so every row is counted at least once.
- **Domain operators** answer what `npm explain`, `pnpm why`, `cargo tree -i`/`-d`, `mvn dependency:tree`, Gradle `dependencyInsight`, `go mod why`, GUAC and Dependency-Track answer (§5).

## 1. Model

- **Terms** (RS): words, dependencies and groups, numbered document-wide; workspaces, local to their graph; graphs; values.
- **Facts:** a predicate's tuples. An identifying predicate's facts (`define`) are the document's; a stated predicate's are a graph's.
- **Spec:** `sorts`; named value `types`; `define` and `state` predicates, each with `columns` (a sort, a union of sorts, or a value type) and optional `roles`; `walks`; `domain`. A host adds its own predicates, each stated per graph; a name the spec holds, or one given twice, is refused (`spec`).
  - Value columns follow term columns; a term column after a value column is refused (`spec`).
  - A column's default role is its sort's name, its union's sort names in camelCase joined by `Or` in declared order (`dependencyOrGroup`), or `value`; repeats are numbered from 2 in column order (`dependency`, `dependency2`). A host's predicates take default roles.
- **Predicate names:** a query names a spec predicate by its name. It reads every declaration of that name the document holds with the spec's signature (RS §8) and place, their facts' union; none such has no facts. A walk, and the domain's `package`, read exactly one.
- **Walk** `W`: `from` (a sort, group or workspace), `roots` (a predicate `(from, dependency)`, identifying when `from` is group, else stated), `step` (identifying, `(dependency, dependency)`), and optionally `replace` (identifying, `(from, dependency, dependency)`), `unresolved` and `incomplete` (predicates of one column of dependencies or groups).
- **Reading** of a source `s`: start at each `r` with `roots(s, r)`, not replaced. A node `n` has an edge, for each `step(n, m)`, to each `t` with `replace(s, m, t)`, or to `m` where `s` replaces `m` by none. A replacement's target is not replaced again.
  - Edges are a set: two steps that `s`'s replacements send to one node are one edge.
  - A reading follows `roots`, `step` and `replace` only, so a source's reading is its own.
- **Reading graph** of `W`: its states are pairs `(s, n)` with `n` in `s`'s reading, and its edges are `s`'s reading edges.
- **Domain:** `{walk, package, sources, unreached?}`, which the domain operators (§5) read.
  - `walk`: the walk they read; `package`: a predicate `(dependency, word)`, so `deps(x)` = `{d | package(d, x)}`; `sources`: a stated predicate whose last term column is the walk's `from`, its term columns the default sources; `unreached`: a further walk, from workspaces, that `dependents`, `dependencies` and `variants` also read.
- **Marks:** an engine may be built with a `marks` query (§7).

## 2. Grammar

Notation as RS §2.

```ebnf
Query    ::= Rows | Paths | Answer
Rows     ::= { op: "match", patterns: [Pattern+], tests?: [Test+], select: [Var+] }
           | { op: "terms", sort: Name }                                     -- every term of the sort
           | { op: "graphs" }
           | { op: "sources", input: Paths }
           | { op: "dependents" | "dependencies", packages: Rows, depth?: Pos,
               within?: Rows }                                               -- §5
           | { op: "introducedBy", packages: Rows, byPackage?: false }       -- §5
           | Set<Rows> | Let<Rows> | Ref
Pattern  ::= { fact: Name, terms: [Slot+], graph?: Var }                     -- §4.1
           | { walk: Name, source: Slot, node: Slot }
           | { closure: Name, from: Slot, to: Slot, depth?: Pos, reflexive?: true }
           | { rows: Rows, terms: [Slot+] }
Slot     ::= Var | "_" | { word: Arg, var?: Var }
Var      ::= String                                                          -- "?" then a name
Test     ::= { var: Var, test: Pred }
Paths    ::= { op: "paths", walk: Name, sources: Rows, targets: Rows, within?: Rows }
           | Let<Paths> | Ref
Answer   ::= { op: "count" | "all" | "reaches" | "graph" | "components", input: Paths }
           | { op: "depth" | "dominators", input: Paths, bySource: Bool }
           | { op: "shortest", input: Paths, k: Pos }
           | { op: "why", packages: Rows, k: Pos, sources?: Rows, within?: Rows,
               total: Bool, bySource: Bool }                                 -- §5
           | { op: "dropped", packages: Rows, sources?: Rows, bySource: Bool } -- §5
           | { op: "variants", workspaces?: Rows }                           -- §5
           | { op: "introducedBy", packages: Rows, byPackage: true }        -- §5
           | { op: "countBy", input: Rows, patterns: [Pattern+], key: Var, by?: [Name*],
               subjects?: Bool }                                             -- §4.5
           | { op: "explain", packages: Rows, sources?: Rows, attach?: [Attach*] } -- §5
           | Let<Answer>
Attach   ::= { name: Name, patterns: [Pattern+], value: Var }
Set<S>   ::= { op: "set", operation: "union" | "intersect" | "except", left: S, right: S }
Let<S>   ::= { op: "let", name: Name, value: Rows | Paths, body: S }
Ref      ::= { op: "ref", name: Name }
Pred     ::= { pred: "eq", value: Json } | { pred: "in", values: [Json+] }
           | { pred: "cmp", op: "<" | "<=" | ">" | ">=", value: Number }
           | { pred: "glob", match: Arg }
           | { pred: "field", name: Name, test: Pred } | { pred: "any", test: Pred }
           | { pred: "and" | "or", tests: [Pred+] } | { pred: "not", test: Pred }
           | { pred: "exists" }
Arg      ::= { arg: "literal", value: String } | { arg: "param", name: Name }
Pos      ::= Nat   -- ≥ 1
Name     ::= String
Bool     ::= true | false
```

## 3. Compilation

Compilation gives each variable a sort and each node its columns, and refuses what the spec rules out. Only params and budgets fail a run.

- **Columns:** a `match` names its columns by `select`; `terms` its one column `?<sort>`; `graphs` `?graph`; `sources` the input's partition (§4.3), or `?source`; `dependents` and `dependencies` `?package`; `introducedBy` the domain `sources` predicate's roles, then `?dependency`. A set operation takes its left operand's.
- **Sorts:** a variable takes the sorts each slot it fills has in common: one sort is that sort, several a union. A column read as a narrower sort gives only its terms of that sort.
- **Safe and stratified:** every variable fills a pattern's slot; recursion is only a walk or closure pattern over a predicate, never a sub-query; a `let` cannot refer to itself; no query creates a term.
  - A reflexive closure binds every term of its sort, each one the document holds because a fact names it.

**Refused at compile**, with the error's rule:

- **C1 `spec`:** a sort or walk the spec lacks; a domain operator on a spec without `domain`.
- **C2 `sort`:**
  - a pattern with other than its predicate's number of terms; `graph` on an identifying predicate; a word slot where no word goes;
  - a variable bound at two sorts that share none; a variable a test or `select` names that no pattern binds; a slot that is no variable, `_` or word slot;
  - a closure over a predicate whose two columns are not one term sort; a rows pattern with other than the rows' number of terms;
  - a set operation over rows whose arity or column sorts differ;
  - `paths` `sources` whose last column is not of the walk's `from`; `targets` or `within` not one column of dependencies; `packages` not one column of words; `variants` `workspaces` not one column of the domain `sources` predicate's first sort;
  - `countBy` whose `key` is neither a value nor a word, or a word with `by`; an `explain` attach that binds `?dependency` to other than a dependency, or whose sources name a `?dependency`;
  - rows, paths or an answer where another goes; a query that is paths.
- **C3 `predicate`:** a pattern naming a predicate the spec does not declare; `explain` attaching a name twice.
- **C4 `value`:** an `eq` or `in` value that is not a JSON value, such as a non-finite number; a `cmp` number that is not finite.
- **C5 `ref`:** a `ref` no enclosing `let` binds. An inner `let` shadows an outer one.
- **C6 `limit`:** a `Pos` that is not a whole number ≥ 1; nesting deeper, or more nodes, than the host's limits. Patterns, tests and `Pred`s are nodes, and a `countBy`'s `by` its `field`s over `exists` (C7).
- **C7 `value`:** a test that fits no value the column's declared type (RS §8) gives: named types followed, each alternative of a union a type there. A word is tested as a string; a dependency, group, workspace, union or graph by no test.
  - `eq` or `in` with a value the type does not accept, or `in` without values; `and` or `or` without tests.
  - `cmp` where the type has no `natural`; `glob` where it has no `string`, `hex` or `enum`.
  - `field` where it has no object with member `name` and no map; its test is checked against that member's or the map's value type.
  - `any` where it has no list; its test is checked against the item type.
  - `json` fits every test, and every place below it is `json`.

## 4. Operators

`⟦e⟧` is the value of `e`. Rows are sets of tuples of terms.

### 4.1 Patterns

- **Fact** `p(s₁ … sₙ)`: the facts of `p`, one slot per column. A variable binds the column's term or value; `_` matches anything; a word slot matches any of its words, bound to `var` where given. `graph` binds the graph of a stated fact.
  - Every graph's facts are read. A workspace is its graph's, so a join on one keeps one graph; a join on a word or a document-wide term crosses graphs.
  - Every stated fact is a row: a term with several values of a predicate has a row per value; nothing picks one.
- **Walk** `W(s, n)`: `n` is in `s`'s reading of `W` (§1).
- **Closure** `p{1,d}(a, b)`: `b` is reached from `a` by 1 to `d` facts of `p` (∞ without `depth`; from 0 with `reflexive`), not replaced. SPARQL's `p+` and `p*`.
- **Rows** `R(s₁ … sₙ)`: the rows of a sub-query, one slot per column.
- **`match`:** the join of its patterns, filtered by its tests, projected onto `select`. `_` in a walk, closure or rows pattern is a term no other slot names.
- **Tests:** a `Pred` is true or false of every value `v`:
  - `eq`: `v`'s canonical JSON (RS §6) equals `value`'s; `in`: `eq` holds for one of `values`.
  - `cmp`: `v` is a number that compares so with `value`.
  - `glob`: `v` is a string that matches one of `match`'s values: `*` matches any run of code points, `?` one code point, and every other character itself.
  - `field`: `v` is an object with member `name`, whose value `test` holds for.
  - `any`: `v` is a list with an element `test` holds for.
  - `and`, `or`, `not`: as in two-valued logic.
  - `exists`: always.
  - A word is tested as a JSON string; `{word: Arg}` is a word tested `in`.
- **`terms`:** every term of the sort the document holds; **`graphs`:** every graph.
- **`set`:** ∪, ∩, −; `except` gives `left` without the rows of `right`, a finished sub-query. It means not stated, not false: a row it keeps is one the document does not state of `right`, which may still hold.

### 4.2 Let and params

- **`let`** binds `name` to `⟦value⟧` in `body`. It is evaluated once.
- A **param** is a string or a list of strings the run supplies.
  - A run first checks every param the plan reads. A missing one fails with `param`; one with more values than the host's limit fails with `limit`.
  - Any string is a valid param name. An empty param list matches nothing.

### 4.3 Paths

`paths` denotes the relation `P = {(s, t, p)}` over the reading graph (§1):

- `s` is the last column of a row of `⟦sources⟧`; the columns before it are the row's **partition**, which stands for every source a row with it ends in, and names the source in answers. One column: the partition is the source.
- `t ∈ ⟦targets⟧`, a dependency;
- `p` is a condensed path (§4.4) from a root state `(s, r)` to a state `(·, t)`.

**Within** `W`: the graph keeps only the edges out of states whose node is in `⟦W⟧`, so every state of a path but its last has its node in `⟦W⟧` (§0). Every selector reads this graph. Cost: linear in it, plus `⟦W⟧`.

A path may pass through other targets. `all` writes its paths as places, and `shortest` and `why` write theirs as chains (§6).

The **graph** of a source is the states and edges on some walk from one of its root states to a target. Its states fall into **reads**, the sources `s` they belong to. The **block** of a read `r` is the states of `r` reached from its root states that reach a target, with the edges between them. A block depends only on its read, so sources that share a read share its block.

**Selectors**, per partition:

| Selector | Partition | Answer per partition | Cost |
|---|---|---|---|
| `count` | `(s, t)` | the number of paths, exact | linear in the graph once, then in each source's graph or in the states with a path to each target, for whichever of the sources and targets with a path are fewer |
| `depth` | `t`, or `(s, t)` with `bySource` | the fewest states of a path, from any source or from `s` | linear in the graph once; with `bySource`, as `count` |
| `shortest k` | `(s, t)` | the first `k` paths in path order | bounded before listing (§6) |
| `all` | `(s, t)` | every path, as places, and their exact count (§6) | as `count`, then linear in its canonical routes (§4.4) and places |
| `reaches` | `s` | whether any path exists, and the caveat from `s` (§7) | linear |
| `graph` | `s` | the graph of `s`, as the blocks of its reads (§6) | linear |
| `components` | — | the strongly connected components of the sources' graphs as one, each with more than one state or an edge from a state to itself (Tarjan, §0) | linear in the graph, then per component with a cycle that reads share, in the states with a path to it |
| `sources` | — | the partitions with a path, as rows | linear |
| `dominators` | `t`, or `(s, t)` with `bySource` | the states other than `t`'s that every path from a root state to a state of `t` passes (§0) | O(m log n) in the sources' graphs as one, or with `bySource` in each source's graph |

- Without `bySource`, `depth` and `dominators` read the sources as one source whose root states are theirs.
- A depth is the number of states of `shortest 1`'s path: a target the source's roots hold has depth 1, as a direct dependent does in `dependents` (§5).
- A state of `t` that every path to `t` passes is `t`'s own, so it is left out. Dominators are states: a node every path passes, but through states of different reads, dominates nothing.
- The sources' graphs as one are their states and edges united. A component of it is a component of every source's graph that holds one of its states.

**Path order:** fewer states first, then the lexicographically lesser sequence of `(read, node)` numbers.

### 4.4 Condensed paths

A path is **condensed** when, in each strongly connected component of the graph it lies in, the states it visits form that component's canonical route between its first and last state there. The canonical route is the shortest, and the lexicographically least among the shortest.

- Condensed paths are simple, since a simple path visits each component in one run.
- The first simple path in path order is condensed: swapping in a component's canonical route never makes a path later. So `shortest 1` is GQL's `ANY SHORTEST`, made deterministic.
- The count from a component depends only on that component, and so does the count into it from a source's root states. Counts are a sum over the acyclic condensation, and exact at any size.
- Paths are counted by their states (§1: edges are a set).

### 4.5 Counts by value

- **`countBy(input, patterns, key, by, subjects)`:** per key, the rows of `⟦input⟧` for which `patterns`, with `input`'s columns bound by its column names, give `key` that key; then the rows for which they give none.
  - A key is the value, or with `by` the member its names reach in turn, or a word. A value with no such member, or no object where a name applies, has no key.
  - A row counts once per distinct key.
  - With `subjects`, each item also lists the rows it counts.
  - Cost: per row of `⟦input⟧` the patterns' join; with `by`, each distinct value parsed once.

## 5. MicroSBOM

- **Sorts:** `dependency`, `group`, and `workspace`, local.
- **Identifying:** `package(dependency, package: word)`, `module(dependency, key: word)`, `dependsOn(parent, child)`, `name(group, name: word)`, `direct(group, dependency)`, `replaced(group, from, to)`, `unresolved(node)`, `incomplete(node)`, a node a dependency or group.
- **Stated:** `tool(word)`, `source(word)`, `run(word)`, `member(workspace, key: word)`, `root(workspace, key: word)`, `memberPackage(workspace, key: word, package: word)`, `group(workspace, key: word, group)`, `unreached(workspace, dependency)`, and the built-ins `generatedBy(value)`, `environment(workspace, value)`, `definedAt(workspace, key: word, value)`, `declaredAt` and `writtenAt` `(workspace, key: word, dependency, value)`.
- **Walks:** `group` from `group` through `direct`, steps `dependsOn`, replaces through `replaced`; `unreached` from `workspace` through `unreached`, steps `dependsOn`. Both flag through `unresolved` and `incomplete`.
- **Domain:** walk `group`, package `package`, sources `group`, so the default sources are the rows `(workspace, key, group)`, a member's groups, partitioned by member; unreached `unreached`.

**Direct operators.** These are not compositions of the core: each defines its answer, cost and budget behaviour, and its definition is the test oracle. `packages` are words; their nodes are `deps(x)`.

- **`why(packages, k, sources, within, total, bySource)`:** why each package is present.
  - Per package `x` and partition `s`, the first `k` paths, in path order, of `⋃ₜ P(s, t)` for `t ∈ deps(x)`, and with `total`, their exact count.
  - `sources` default to the domain's. Without `bySource`, one partition per `x`.
  - Ordered by `x`, then `s`. Partitions with no path are left out. `within` as in §4.3.
  - Cost: as `count` and `shortest k`.
- **`introducedBy(packages, byPackage)`:** the direct dependencies that bring a package in.
  - Rows of the domain `sources` predicate's terms with a dependency `r` appended, `(…, g, r)`, with `direct(g, r)` such that some path of `P(g, ·, ⋃ deps(x))` starts at `r`. The case `r ∈ deps(x)` counts.
  - Answered by one backward reachability per reading graph, read only at nodes with a path to `deps(x)` in some reading, at linear cost.
  - With `byPackage`, an answer: per package `x`, the rows `introducedBy({x})` gives. Packages with none are left out.
- **`dependents(packages, depth, within)`:** packages that bring a package in.
  - The packages named by a node `a` in some source's reading, or in a reading of the domain's `unreached` walk, with a path of 1 to `depth` edges (∞ without `depth`) from `a` to `deps(x)` in that reading.
  - Reachability is per reading, because two dependencies of one package differ below (RS §5). So it is not a reverse closure lifted to packages.
  - With `within`, every node of the path from `a` but its last is in `⟦W⟧`.
  - Cost: linear in the reading graphs, read only at nodes with a path to `deps(x)` in some reading.
- **`dependencies(packages, depth, within)`:** packages a package brings in.
  - The packages named by a node `b` with a path of 1 to `depth` edges from a node of `deps(x)` to `b` in some source's reading, or in a reading of the domain's `unreached` walk.
  - The mirror of `dependents`. Each source's replacements apply: it is not a closure lifted to packages.
  - Cost: linear in the reading graphs, read only at nodes with a path to or from `deps(x)` in some reading.
- **`dropped(packages, sources, bySource)`:** what taking packages out would take with them.
  - Per source `s`: `R` is the states of its graph reached from its root states, `D` those of `R` whose node is in `deps(x)` for an `x` in `packages`, and `K` those reached from root states outside `D` along edges between states outside `D`. The states of `R − D − K` are those `D` dominates (§0).
  - It gives the dependencies in no `deps(x)` with a state in `R` and none in `K`, and the packages, not in `packages`, named by a node with a state in `R` and by none with a state in `K`, each with `s`'s caveat (§7).
  - With `bySource`, one item per partition, ordered by it; without, one item for all sources, read as one. Items with no dependency are left out. `sources` as in `why`.
  - Cost: linear in the graph once, then per item in the states of `R` with a path to a state of `D`.
- **`variants(workspaces)`:** packages that one workspace reads in several ways.
  - Per workspace (default: every workspace a domain `sources` row names), each package named by two or more distinct dependencies that the readings of the workspace's sources and its `unreached` reading reach, with those dependencies.
  - Package ids are opaque (RS §3), so versions of one name are not compared.
- **`explain(packages, sources, attach)`:** why each package is present, as one graph with what facts say of it.
  - Per package `x`, the graphs (§4.3) of `paths(walk, sources, deps(x))`, united over sources. Packages with no path are left out.
  - Each attach is matched at each state `(s, n)` with the sources' column names bound to the row of `s` and `?dependency` to `n`; one whose patterns name no `?dependency` only at root states. Each `value` it gives is an attribution of the state.
  - Cost: linear in the reading graphs per package, plus per state, edge and value.

**Compositions:**

- Members affected by `x`: `sources(paths("group", {?workspace ?key ?group | group(…)}, deps(x)))`.
- Direct dependents: `dependents(…, depth: 1)`; direct dependencies as read: `dependencies(…, depth: 1)`.
- Packages `x` brings in only through packages `M`: `dependencies(x) − dependencies(x, within: terms(dependency) − deps(M))`.

## 6. Answers

A run returns its value or a failure, never both, with its caveat and stats. A stream yields the value's items in chunks, then an `end` with the rest:

```ebnf
Chunk   ::= { chunk: "items", value: { sort: Name, items: [Item+] } }  -- a run of the value's items
          | { chunk: "end", status: "ok", problems: [Problem*], stats: Stats }
          | { chunk: "end", status: "error", error: Error, problems: [Problem*], stats: Stats }
Error   ::= { kind: Failure, rule?: Rule, message: String }            -- rule on query only
Problem ::= { kind: "unresolved" | "incomplete", dependencies?: [Nat+], groups?: [Nat+] }
Flagged ::= { dependencies?: [Nat+], groups?: [Nat+] }                 -- at least one; §7
Stats   ::= { ms: Number, steps: Nat, held: Nat, built: Nat }          -- held, built in bytes
Failure ::= "steps" | "time" | "memory" | "query"
Rule    ::= "param" | "limit"                                         -- §9
```

**Terms** are written as numbers:

| Term | Written as |
|---|---|
| word | its index in `words` |
| dependency, group | its number |
| union | `n·k + j` (RS §3): `n` the term as its own sort is written, a workspace its index among all workspaces in graph order; `j` its sort's place among the union's `k` sorts in the order word, dependency, group, workspace. In a dependency or group column, dependency 3 is 6 and group 3 is 7. |
| workspace | its graph's index, then its number in that graph |
| graph | its index in `graphs` |
| value | its canonical JSON |

Terms of a sort ascend by their numbers, values by canonical JSON in code-unit order. A row is its columns written in order, flat; rows ascend column by column. A partition is written as a row; a lone source as its term.

| Sort | Item | Order |
|---|---|---|
| `rows` | a row | ascending, column by column |
| `count` | `{source, target, count}`, count exact | source, then target |
| `depth` | `{source?, target, depth}` | source, then target |
| `shortest` | `{source, target, chains: [Chain*], paths: [Nat+]}` | target, then source; paths in path order |
| `all` | `{source, target, count, places: [Place*], starts: [Nat+]}` | source, target; places as numbered; starts ascending |
| `reaches` | `{source, reaches, unresolved?: Flagged, incomplete?: Flagged}`, every source | source |
| `components` | `{reads: [Read+], dependencies: [Nat+]}` | more states first, then the lesser first state; reads and dependencies ascending |
| `graph` | `{read, dependencies: [Nat+], edges: [[Nat, Nat]*]}` or `{source, reads: [Read+]}` | by source: the blocks of its reads not listed before, by read, then the source; dependencies and edges ascending |
| `why` | `{package, source?, chains: [Chain*], paths: [Nat+], total?}` | package, then source; paths in path order |
| `dominators` | `{source?, target, chains: [Chain*], dominators?: Nat}` | source, then target |
| `dropped` | `{source?, dependencies: [Nat+], packages: [Nat*], unresolved?: Flagged, incomplete?: Flagged}` | source; dependencies and packages ascending |
| `variants` | `{workspace, package, dependencies: [Nat+]}` | workspace, then package |
| `countBy` | `{count: Pos, key: Nat \| Json, subjects?: [Row+]}`, then `{none: Pos, subjects?: [Row+]}` | key ascending; `none` last, left out at 0; rows ascending |
| `introducedBy` | `{package, uses: [Row+]}` | package; uses ascending |
| `explain` | `{package, states: [[Read, Nat]+], edges: [[Nat, Nat]*], attributions: [{state: Nat, name, value}*]}` | package; states ascending; edges as indices into `states`, ascending; attributions by state, then `attach` order, then value |

- A read is its source's term, written in place in a chain, place or state.
- A stream's `items` chunks hold the items in order; joined, they are the value. Each holds at least one item, but an empty value is one chunk. A stream option bounds the bytes of a chunk's items, which one item may exceed; where chunks break is the engine's, only their join is specified.
- A `graph` block of read `r` lists its states `(r, n)` as `dependencies`, by `n`. `edges` are `[i, j]` per edge between them, as indices into `dependencies`.
- A source's `reads` are its graph's reads, ascending. Its graph is rebuilt from their blocks: states `(r, n)` for each `r` in order, then each `n` of `r`'s block; edges `[o(r) + i, o(r) + j]` per `[i, j]` of `r`'s block, where `o(r)` counts the states before `r`'s.
- `shortest` and `why` write paths as **chains**, one per distinct suffix of a listed path by its states: `[r, n]` for a last state `(r, n)`, and `[r, n, c]` for a state `(r, n)` followed by chain `c`'s states.
  - Chains are numbered from 0 across the value's items in order, so an item may name an earlier item's chains.
  - An item's `chains` are the suffixes of its paths no earlier item lists: per path in order, from its last state back to its first, each suffix not yet listed takes the next number. So `c` precedes its chain.
  - A path is the number of its first state's chain.
- `dominators` writes a target's dominators as one such path, nearest first. `dominators` is the nearest's chain, absent when none.
- `all` writes paths as **places** `[r, n, c*]`: a state `(r, n)` and the places a path may take after it.
  - The place of a prefix `q` of a path of the value is its last state and, ascending by state, the place of `q` extended by each state a path of the value takes after `q`. Places with the same state and the same `c` are one.
  - `starts` are the places of root states that begin a path of the value from `s` to any target, ascending by state.
  - Places are numbered from 0 across the value's items in order: depth first from each start in order, along `c` in order, each place takes the next number after its `c`.
- Counts are natural numbers of any size.
- `count`, `depth`, `shortest`, `all` and `dominators` leave out pairs with no path; only `reaches` lists every source.

## 7. Unresolved nodes and the caveat

- **Flags.** A dependency or group is incomplete when the document states the walk's `incomplete` of it, else unresolved when it states the walk's `unresolved` of it.
- **Marks.** An engine built with a `marks` query, rows of one column of dependencies, counts each as unresolved. Refused (`sort`) at build otherwise.
- **What a term hides.** An unresolved dependency may have steps beyond those it lists, and an unresolved group roots beyond those it lists. An incomplete one has them. An answer is exact for the document as stated, and the caveat lists every flagged term that could change it.
- **Caveat.** An operator adds each flagged term whose list it reads. Reading a walk from a source reads its roots and the steps of each node its reading holds.
  - A walk pattern, `paths` and its selectors, `why`, `explain`, `dropped` and `introducedBy` read their sources' readings; `paths` and `why` under `within` read only the steps of nodes in `⟦W⟧`.
  - `introducedBy` reads from every source, and `dependencies` from every source of its walks; `dependents`, which asks what reaches a node, adds every flagged term of its walks.
  - `reaches` gives each source's caveat, and `dropped` each item's. Hidden steps cut both ways in `dropped`: one from a state of `K` may keep a dependency it lists, and one below `D` may reach a dependency it leaves out.
  - A closure over a walk's `step` reads the steps of each node it steps from: each node it reaches short of `depth` from the terms the other fact and rows patterns, with their word slots, allow `from`, or every flagged dependency where none binds `from`, as `dependents` does.
  - A fact pattern over a walk's `roots` or `step` reads the lists of the terms its first column binds: each flagged term the other fact and rows patterns, with their word slots, allow it, or every one where that column is `_` or none binds it.
- **Problems.** The run's caveat is its `problems`, kept on failure too: `incomplete` the incomplete terms it read, `unresolved` the rest, each as dependencies and groups, a list left out when empty and a problem when both are. `reaches` and `dropped` split each item's caveat the same way.

## 8. Budgets

- **B1 Steps bound all work.** Every unit of work is charged:
  - a term, fact, row, node, edge or state visited or written;
  - a row and a bitset word in a set operation or join;
  - a place or chain built, and a path listed as a chain;
  - an answer item written, and each term, state, edge, place, `c` entry, start, chain and attribution in it;
  - a value `countBy` keys, and with `by`, one per 8 bytes of its text;
  - a machine word of a count added;
  - a value a test applies to, a `glob` one more per 8 of its bytes times the text's.

  An engine's work in a run is at most a constant times its steps.
- **B2 Past the step budget,** the run fails `steps`. Work is charged before it is done, and a charge the budget left cannot pay fails unspent, so `steps` never passes the budget.
- **B3 Listings check first.** `shortest k` and `why` bound their listing's steps before listing and fail if the budget left cannot pay.
- **B4 Time limit:** wall-clock milliseconds from the run's start, checked at least once per fixed amount of work in every phase, writing included. Past it, the run fails `time` within that amount of work or the rest of one charge in progress, plus one copy or release of memory the run holds. A stream's clock stops in the pauses between its chunks.
- **B5 Memory limit:** the bytes the run holds at once of everything that grows with its input or answer: rows, indexes, readings, relations, listings, scratch, the answer, the cache entries it uses (B6), and the chunk being written; `held` is the most. Bytes are counted before they are allocated, as an upper bound when their number is not yet known, and a run fails `memory` instead of taking them past its limit, so `held` never passes it. `built` is the bytes of the cache entries the run keeps for later runs. A stream holds its answer, or what it needs to write the rest of it, until it is closed or fails. A chunk or `end` beyond the host's largest string fails `memory`, the `end` then without its problems. Each engine counts its own bytes, so engines need not agree on `held` or `built`. A run has no limit of its own unless its host sets one. One engine memory holds what documents and engines hold, a document several engines share counted once, and every run and kept cache entry (B6); it has no limit unless the host sets one. What would take it past that limit first frees entries no unended run uses (B6); then a run fails `memory`, and an engine build is refused.
- **B6 Cache.** Indexes, readings and the like are built when a run first needs them and kept for later runs, failed ones' too. The first time a run uses an entry, building it or finding it kept, it is charged the steps the build charged and holds the entry's bytes until it ends; finding it also raises `held` to the most the build held. So a run's value, steps, `held` and the limit it fails do not depend on the cache; its time and `built` do. Whether it fails the engine memory's limit (B5) may depend on what else the engine memory holds and runs. The engine keeps its entries' bytes within its cache limit, which the host may set; by default it is the bytes the engine holds for its document, at least 64 MB and at most 500 MB. Past it when a run starts or ends, and as far as a draw needs when the engine memory is short (B5), below the cache limit if need be, the entries that no unended run uses go, each with the entries built from it: those missing an entry they were built from first, then those larger than the limit, then the least recently used, an entry counting as used whenever one built from it is; an entry larger than the limit lasts only while a run holds it.
- **B7 Fails whole.** A failed run returns no part of an answer. A stream ends with exactly one `end`, its last chunk; items it yields before an error `end` are partial.

## 9. Failures

| Where | Kind | Rule | Cause |
|---|---|---|---|
| compile | — (thrown) | `spec`, `sort`, `predicate`, `value`, `ref`, `limit` | C1–C7 |
| engine build | — (thrown) | `spec` | a spec the document's predicates do not fit (§1) |
| engine build | — (thrown) | `sort` | marks that are not one column of dependencies (§7) |
| run | `query` | `param` | a missing param |
| run | `query` | `limit` | too many param values; a budget, time or memory limit that is no number |
| run | `steps`, `time`, `memory` | — | B2, B4, B5 |
| engine build | — (thrown) | `engineMemory` | past the engine memory limit (B5) |

No well-sorted query is refused for its shape.

## 10. Example

RS §10's Maven reactor, as the engine numbers it:

- Words: 0 `main`, 1 `maven`, 2 `org.example:a`, 3 `org.example:b`, 4 `org.example:parent`, 5 failureaccess 1.0.1, 6 failureaccess 1.0.2, 7 guava, 8 jimfs, 9 `pkg:maven/org.example/a@1.0`, 10 `pom.xml`, 11 `test`.
- Dependencies: 0 module `a`, 1 failureaccess 1.0.1, 2 failureaccess 1.0.2, 3 guava with 1.0.1, 4 guava with 1.0.2, 5 jimfs. `dependsOn`: 0→4, 3→1, 4→2, 5→4.
- Groups: 0 `b` main (direct 0 and 5; `replaced(0, 4, 3)`), 1 `a` main and 2 `a` test (direct 4).
- One graph, with workspace `[0,0]`: `tool(maven)`, `source(pom.xml)`, members `a`, `b` and `parent`, `group` rows `(a, 1)`, `(a, 2)`, `(b, 0)`, `environment`, `definedAt` of each member, `declaredAt(a, 4)`.

Notation: `{?a | …}` is a `match` selecting `?a`; `reads[W](s, n)` a walk pattern, `p{1,∞}(a, b)` a closure, `@?g` a fact's graph, `?v ~ test` a test, `"x"` a word. The block below holds each example as the engine reads it, with its answer; a test runs them. In order:

1. `{?w ?k ?grp ?d | group(?w, ?k, ?grp), name(?grp, "test"), reads[group](?grp, ?d)}`: `a`'s test group reads guava 4 and 1.0.2.
2. `{?x | package(?j, "jimfs"), dependsOn{1,∞}(?j, ?d), package(?d, ?x)}`: guava and 1.0.2, not replaced.
3. `{?x ?d | package(?d, {word: $ids, var: ?x})}` with `ids` guava and jimfs.
4. `{?g ?t | @?g tool(?t)}`: graph 0's tool, `maven`.
5. `{?w ?k | member(?w, ?k)} except {?w ?k | group(?w, ?k, _)}`: `parent`, a member without groups.
6. `{?grp | deps(guava)(?d), direct(?grp, ?d)}`: a rows pattern.
7. `{?k | definedAt(_, ?k, ?at), ?at ~ field(file, glob("*/pom.xml"))}`: `a` and `b`.
8. `terms(workspace)`.
9. `count(paths(group, terms(group), deps(1.0.2)))`: one path from each of `a`'s groups.
10. `depth` by source over the default sources: `a`'s member partition `[0,0,2]`.
11. `sources` of the paths to 1.0.1: `b`.
12. `why` of 1.0.2, `k` 3, with total, by source: `a` reads it through guava in main and test.
13. `introducedBy` of 1.0.2: rows `(workspace, key, group, dependency)`.
14. `dependents` of 1.0.1: guava and jimfs, through `b`'s replacement.
15. `dependencies` of jimfs: 1.0.1 and guava, by the same reading.
16. `dropped` of guava by source: `a` loses 1.0.2, `b` 1.0.1.
17. `variants`: workspace `[0,0]` reads guava as 3 and 4.
18. `countBy(terms(workspace), environment(?workspace, ?v), key ?v, by ["java"])`.
19. `explain` of 1.0.2 attaching `declaredAt` and `definedAt`: `a`'s declaration of guava and `a`'s file on the root states 1 and 3.

```json
[
{"query":{"op":"match","patterns":[{"fact":"group","terms":["?w","?k","?grp"]},{"fact":"name","terms":["?grp",{"word":{"arg":"literal","value":"test"}}]},{"walk":"group","source":"?grp","node":"?d"}],"select":["?w","?k","?grp","?d"]},"answer":[[0,0,2,2,2],[0,0,2,2,4]]},
{"query":{"op":"match","patterns":[{"fact":"package","terms":["?j",{"word":{"arg":"literal","value":"pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar"}}]},{"closure":"dependsOn","from":"?j","to":"?d"},{"fact":"package","terms":["?d","?x"]}],"select":["?x"]},"answer":[[6],[7]]},
{"query":{"op":"match","patterns":[{"fact":"package","terms":["?d",{"word":{"arg":"param","name":"ids"},"var":"?x"}]}],"select":["?x","?d"]},"params":{"ids":["pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar","pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar"]},"answer":[[7,3],[7,4],[8,5]]},
{"query":{"op":"match","patterns":[{"fact":"tool","terms":["?t"],"graph":"?g"}],"select":["?g","?t"]},"answer":[[0,1]]},
{"query":{"op":"set","operation":"except","left":{"op":"match","patterns":[{"fact":"member","terms":["?w","?k"]}],"select":["?w","?k"]},"right":{"op":"match","patterns":[{"fact":"group","terms":["?w","?k","_"]}],"select":["?w","?k"]}},"answer":[[0,0,4]]},
{"query":{"op":"match","patterns":[{"rows":{"op":"match","patterns":[{"fact":"package","terms":["?d",{"word":{"arg":"literal","value":"pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"}}]}],"select":["?d"]},"terms":["?d"]},{"fact":"direct","terms":["?grp","?d"]}],"select":["?grp"]},"answer":[[1],[2]]},
{"query":{"op":"match","patterns":[{"fact":"definedAt","terms":["_","?k","?at"]}],"tests":[{"var":"?at","test":{"pred":"field","name":"file","test":{"pred":"glob","match":{"arg":"literal","value":"*/pom.xml"}}}}],"select":["?k"]},"answer":[[2],[3]]},
{"query":{"op":"terms","sort":"workspace"},"answer":[[0,0]]},
{"query":{"op":"count","input":{"op":"paths","walk":"group","sources":{"op":"terms","sort":"group"},"targets":{"op":"match","patterns":[{"fact":"package","terms":["?d",{"word":{"arg":"literal","value":"pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar"}}]}],"select":["?d"]}}},"answer":[{"count":1,"source":1,"target":2},{"count":1,"source":2,"target":2}]},
{"query":{"op":"depth","bySource":true,"input":{"op":"paths","walk":"group","sources":{"op":"match","patterns":[{"fact":"group","terms":["?workspace","?key","?group"]}],"select":["?workspace","?key","?group"]},"targets":{"op":"match","patterns":[{"fact":"package","terms":["?d",{"word":{"arg":"literal","value":"pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar"}}]}],"select":["?d"]}}},"answer":[{"depth":2,"source":[0,0,2],"target":2}]},
{"query":{"op":"sources","input":{"op":"paths","walk":"group","sources":{"op":"match","patterns":[{"fact":"group","terms":["?workspace","?key","?group"]}],"select":["?workspace","?key","?group"]},"targets":{"op":"match","patterns":[{"fact":"package","terms":["?d",{"word":{"arg":"literal","value":"pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar"}}]}],"select":["?d"]}}},"answer":[[0,0,3]]},
{"query":{"op":"why","packages":{"op":"match","patterns":[{"fact":"package","terms":["_",{"word":{"arg":"literal","value":"pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar"},"var":"?package"}]}],"select":["?package"]},"k":3,"total":true,"bySource":true},"answer":[{"chains":[[1,2],[1,4,0],[2,2],[2,4,2]],"package":6,"paths":[1,3],"source":[0,0,2],"total":2}]},
{"query":{"op":"introducedBy","packages":{"op":"match","patterns":[{"fact":"package","terms":["_",{"word":{"arg":"literal","value":"pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar"},"var":"?package"}]}],"select":["?package"]}},"answer":[[0,0,2,1,4],[0,0,2,2,4]]},
{"query":{"op":"dependents","packages":{"op":"match","patterns":[{"fact":"package","terms":["_",{"word":{"arg":"literal","value":"pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar"},"var":"?package"}]}],"select":["?package"]}},"answer":[[7],[8]]},
{"query":{"op":"dependencies","packages":{"op":"match","patterns":[{"fact":"package","terms":["_",{"word":{"arg":"literal","value":"pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar"},"var":"?package"}]}],"select":["?package"]}},"answer":[[5],[7]]},
{"query":{"op":"dropped","packages":{"op":"match","patterns":[{"fact":"package","terms":["_",{"word":{"arg":"literal","value":"pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"},"var":"?package"}]}],"select":["?package"]},"bySource":true},"answer":[{"dependencies":[2],"packages":[6],"source":[0,0,2]},{"dependencies":[1],"packages":[5],"source":[0,0,3]}]},
{"query":{"op":"variants"},"answer":[{"dependencies":[3,4],"package":7,"workspace":[0,0]}]},
{"query":{"op":"countBy","input":{"op":"terms","sort":"workspace"},"patterns":[{"fact":"environment","terms":["?workspace","?v"]}],"key":"?v","by":["java"]},"answer":[{"count":1,"key":"21.0.3"}]},
{"query":{"op":"explain","packages":{"op":"match","patterns":[{"fact":"package","terms":["_",{"word":{"arg":"literal","value":"pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar"},"var":"?package"}]}],"select":["?package"]},"attach":[{"name":"declaredAt","patterns":[{"fact":"declaredAt","terms":["?workspace","?key","?dependency","?v"]}],"value":"?v"},{"name":"definedAt","patterns":[{"fact":"definedAt","terms":["?workspace","?key","?v"]}],"value":"?v"}]},"answer":[{"attributions":[{"name":"declaredAt","state":1,"value":{"end":961,"file":"a/pom.xml","start":812}},{"name":"definedAt","state":1,"value":{"file":"a/pom.xml"}},{"name":"declaredAt","state":3,"value":{"end":961,"file":"a/pom.xml","start":812}},{"name":"definedAt","state":3,"value":{"file":"a/pom.xml"}}],"edges":[[1,0],[3,2]],"package":6,"states":[[1,2],[1,4],[2,2],[2,4]]}]}
]
```

## 11. Earlier operators

| Earlier | Here |
|---|---|
| `nodes(kind)` | `terms(sort)`; packages `{?x \| package(_, ?x)}`; members `{?w ?k \| member(?w, ?k)}`; producers `graphs` |
| `nodes(kind, field, match)` | a `match` with a word slot or a test |
| `follow`, `listers` | a fact pattern |
| `steps`, `reverseSteps` | a closure pattern |
| `subjects`, `at`, `up`, `under`, `ends`, `direct` | a `match` over the facts that place them; `select` the columns wanted |
| `where`, `where … negate` | a fact pattern and a test; `except` |
| `countBy(…, overlay, via)` | `countBy(…, patterns, key)` |
| `explain(…, overlays)` | `explain(…, attach)` |
| `unresolvedOverlays`, a walk's `marks` slot | the engine's `marks` query |
| `paths`, selectors, domain operators | kept; sources are rows |
