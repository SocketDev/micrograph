use serde_json::{Value, json};

use crate::facts::{BNode, BWord, Builder, Document, PredicateId, Relation, Sort, Term, Union};
use crate::work::Work;
use crate::work::unmetered;
use crate::workspace::read::Defined;
use crate::workspace::{
    Completeness, Cut, FormBreak, Projection, RecordOf, cut, lockfile_form_breaks, project,
};

// One graph, built fact by fact.
pub(crate) struct Facts {
    builder: Builder,
    work: Work,
    // A fact's workspace; none for the graph's own facts.
    stated: Vec<(Option<u32>, &'static str, Vec<Stated>)>,
    pub workspace: u32,
}

#[derive(Clone)]
pub(crate) enum Stated {
    Word(&'static str),
    Node(BNode),
    Value(Value),
}

impl Facts {
    pub(crate) fn new() -> Facts {
        let mut work = unmetered();
        Facts {
            builder: Builder::new(&mut work),
            work,
            stated: Vec::new(),
            workspace: 0,
        }
    }

    pub(crate) fn predicate(&self, name: &str) -> PredicateId {
        self.builder.predicate(name).expect("a built-in")
    }

    pub(crate) fn word(&mut self, text: &str) -> BWord {
        self.builder.word(text).expect("a word")
    }

    pub(crate) fn define(&mut self, name: &str, terms: &[Term]) {
        let predicate = self.predicate(name);
        self.builder.define(predicate, terms).expect("defined");
    }

    pub(crate) fn package(&mut self, id: &str) -> BNode {
        let node = self.builder.dependency().expect("a dependency");
        let word = self.word(id);
        self.define("package", &[Term::Node(node), Term::Word(word)]);
        node
    }

    pub(crate) fn module(&mut self, key: &str) -> BNode {
        let node = self.builder.dependency().expect("a dependency");
        let word = self.word(key);
        self.define("module", &[Term::Node(node), Term::Word(word)]);
        node
    }

    pub(crate) fn on(&mut self, parent: BNode, children: &[BNode]) {
        for &child in children {
            self.define("dependsOn", &[Term::Node(parent), Term::Node(child)]);
        }
    }

    pub(crate) fn flag(&mut self, node: BNode, flag: &str) {
        self.define(flag, &[Term::Node(node)]);
    }

    pub(crate) fn group(
        &mut self,
        name: &str,
        direct: &[BNode],
        replaced: &[(BNode, BNode)],
    ) -> BNode {
        let group = self.builder.group().expect("a group");
        let word = self.word(name);
        self.define("name", &[Term::Node(group), Term::Word(word)]);
        for &dependency in direct {
            self.define("direct", &[Term::Node(group), Term::Node(dependency)]);
        }
        for &(from, to) in replaced {
            self.define(
                "replaced",
                &[Term::Node(group), Term::Node(from), Term::Node(to)],
            );
        }
        group
    }

    // A fact of the current workspace: its terms after the workspace.
    pub(crate) fn state(&mut self, name: &'static str, terms: &[Stated]) {
        self.stated
            .push((Some(self.workspace), name, terms.to_vec()));
    }

    pub(crate) fn state_graph(&mut self, name: &'static str, terms: &[Stated]) {
        self.stated.push((None, name, terms.to_vec()));
    }

    pub(crate) fn member(&mut self, key: &'static str, groups: &[BNode]) {
        self.state("member", &[Stated::Word(key)]);
        for &group in groups {
            self.state("group", &[Stated::Word(key), Stated::Node(group)]);
        }
    }

    pub(crate) fn finish(mut self) -> Document {
        let stated: Vec<(Option<u32>, PredicateId, Vec<Stated>)> = self
            .stated
            .iter()
            .map(|(workspace, name, terms)| (*workspace, self.predicate(name), terms.clone()))
            .collect();
        let mut words = Vec::new();
        for (_, _, terms) in &stated {
            for term in terms {
                if let Stated::Word(text) = term {
                    words.push(self.word(text));
                }
            }
        }
        let tool = self.word("test");
        let tool_predicate = self.predicate("tool");
        let mut graph = self.builder.graph();
        let workspaces = stated
            .iter()
            .filter_map(|(workspace, _, _)| workspace.map(|workspace| workspace + 1))
            .max()
            .unwrap_or(1);
        for _ in 0..workspaces {
            graph.workspace();
        }
        graph
            .state(tool_predicate, &[Term::Word(tool)])
            .expect("stated");
        let mut words = words.into_iter();
        for (workspace, predicate, terms) in &stated {
            let mut all: Vec<Term> = workspace.map(Term::Workspace).into_iter().collect();
            for term in terms {
                all.push(match term {
                    Stated::Word(_) => Term::Word(words.next().expect("made")),
                    Stated::Node(node) => Term::Node(*node),
                    Stated::Value(value) => Term::Value(value),
                });
            }
            graph.state(*predicate, &all).expect("stated");
        }
        self.builder.finish(&mut self.work).expect("finished")
    }
}

fn breaks(doc: &Document) -> Vec<FormBreak> {
    lockfile_form_breaks(doc, &mut unmetered()).expect("checked")
}

fn rows(doc: &Document, relation: Relation<'_>) -> Vec<Vec<u32>> {
    let mut rows = Vec::new();
    doc.each_fact(relation, |tuple| rows.push(tuple.to_vec()));
    rows.sort_unstable();
    rows
}

// A document's facts as text, values by their canonical JSON.
fn written(doc: &Document) -> String {
    let mut out = String::new();
    let words: Vec<&str> = doc.words().iter().collect();
    out.push_str(&format!("words {words:?}\n"));
    let relation =
        |out: &mut String, name: &str, predicate: PredicateId, relation: Relation<'_>| {
            let columns = &doc.predicates()[predicate as usize].columns;
            for tuple in rows(doc, relation) {
                let terms: Vec<String> = tuple
                    .into_iter()
                    .zip(columns.iter())
                    .map(|(term, sort)| match sort {
                        Sort::Value(_) => doc.values().canonical(term),
                        _ => term.to_string(),
                    })
                    .collect();
                out.push_str(&format!("{name}({})\n", terms.join(", ")));
            }
        };
    for (predicate, declared) in doc.predicates().iter().enumerate() {
        relation(
            &mut out,
            &declared.name,
            predicate as PredicateId,
            doc.define(predicate as PredicateId),
        );
    }
    for (at, graph) in doc.graphs().enumerate() {
        out.push_str(&format!(
            "graph {at} of {} workspaces\n",
            graph.workspaces()
        ));
        for (predicate, found) in graph.relations() {
            let name = &doc.predicates()[predicate as usize].name;
            relation(&mut out, name, predicate, found);
        }
    }
    out
}

// Each record as `name -> names`, with its completeness and files.
fn shown(doc: &Document, projection: &Projection<'_>) -> Vec<String> {
    let name = |record: &RecordOf| match *record {
        RecordOf::Package(word) | RecordOf::Member(word) => doc.words().get(word).to_string(),
    };
    projection
        .records
        .iter()
        .map(|record| {
            let below = record.depends_on.as_ref().map_or("?".to_string(), |below| {
                below.iter().map(name).collect::<Vec<_>>().join(",")
            });
            let completeness = match record.completeness {
                Completeness::Complete => "",
                Completeness::Unknown => " unknown",
                Completeness::Incomplete => " incomplete",
            };
            let files = record.files.join(",");
            format!("{} -> {below}{completeness} [{files}]", name(&record.of))
        })
        .collect()
}

fn projected(doc: &Document) -> Vec<String> {
    let projections = project(doc, 0, &mut unmetered()).expect("projected");
    shown(doc, &projections[0])
}

fn cut_out(doc: &Document, packages: &[&str]) -> Cut {
    let words: Vec<u32> = packages
        .iter()
        .map(|id| doc.words().find(id).expect("a package"))
        .collect();
    let package = doc.define(doc.predicate("package").expect("built-in"));
    let dependencies: Vec<u32> = rows(doc, package)
        .into_iter()
        .filter(|fact| words.contains(&fact[1]))
        .map(|fact| fact[0])
        .collect();
    cut(doc, 0, 0, &dependencies, &mut unmetered()).expect("cut")
}

fn chain() -> Document {
    let mut facts = Facts::new();
    let c = facts.package("c");
    let b = facts.package("b");
    facts.on(b, &[c]);
    let a = facts.package("a");
    facts.on(a, &[b]);
    let main = facts.group("main", &[a], &[]);
    facts.member("app", &[main]);
    facts.state("root", &[Stated::Word("app")]);
    facts.state(
        "writtenAt",
        &[
            Stated::Word("app"),
            Stated::Node(b),
            Stated::Value(json!({"file": "app.lock"})),
        ],
    );
    facts.state(
        "definedAt",
        &[
            Stated::Word("app"),
            Stated::Value(json!({"file": "app.toml"})),
        ],
    );
    facts.finish()
}

// a and b bring in each other.
fn cycle() -> Document {
    let mut facts = Facts::new();
    let a = facts.package("a");
    let b = facts.package("b");
    facts.on(a, &[b]);
    facts.on(b, &[a]);
    let main = facts.group("main", &[a], &[]);
    facts.member("app", &[main]);
    facts.state(
        "declaredAt",
        &[
            Stated::Word("app"),
            Stated::Node(a),
            Stated::Value(json!({"file": "app.toml"})),
        ],
    );
    facts.finish()
}

#[test]
fn a_chain_is_in_lockfile_form() {
    assert_eq!(breaks(&chain()), Vec::new());
}

#[test]
fn a_cycle_is_in_lockfile_form() {
    assert_eq!(breaks(&cycle()), Vec::new());
}

#[test]
fn a_self_loop_is_in_lockfile_form() {
    let mut facts = Facts::new();
    let a = facts.package("a");
    facts.on(a, &[a]);
    let main = facts.group("main", &[a], &[]);
    facts.member("app", &[main]);
    assert_eq!(breaks(&facts.finish()), Vec::new());
}

#[test]
fn reports_an_unreached_dependency_a_group_reads_alike() {
    let mut facts = Facts::new();
    let a = facts.package("a");
    let main = facts.group("main", &[a], &[]);
    facts.member("app", &[main]);
    facts.state("unreached", &[Stated::Node(a)]);
    let found = breaks(&facts.finish());
    assert_eq!(found.len(), 1);
    assert!(found[0].detail.contains("unreached"), "{}", found[0].detail);
}

#[test]
fn reports_a_group_reading_an_unusual_dependency_without_a_replacement() {
    // main reads b with nothing below, test reads b with c below: test's b
    // is not the usual one, so its tree needs a replacement.
    let mut facts = Facts::new();
    let c = facts.package("c");
    let plain = facts.package("b");
    let with_c = facts.package("b");
    facts.on(with_c, &[c]);
    let on_plain = facts.package("a");
    facts.on(on_plain, &[plain]);
    let on_with_c = facts.package("a");
    facts.on(on_with_c, &[with_c]);
    let main = facts.group("main", &[on_plain], &[]);
    let test = facts.group("test", &[on_with_c], &[]);
    facts.member("app", &[main, test]);
    assert_eq!(breaks(&facts.finish()).len(), 1);
}

#[test]
fn reports_a_replacement_to_two_dependencies() {
    let mut facts = Facts::new();
    let b = facts.package("b");
    let other = facts.package("b");
    let c = facts.package("c");
    facts.on(other, &[c]);
    let third = facts.package("b");
    facts.on(third, &[other]);
    let a = facts.package("a");
    facts.on(a, &[b]);
    let main = facts.group("main", &[a], &[(b, other), (b, third)]);
    facts.member("app", &[main]);
    assert_eq!(breaks(&facts.finish()).len(), 1);
}

#[test]
fn projects_a_chain_with_its_files() {
    assert_eq!(
        projected(&chain()),
        [
            "a -> b []",
            "b -> c [app.lock]",
            "c ->  []",
            "app -> a [app.toml]",
        ]
    );
}

#[test]
fn projects_a_cycle_once_round() {
    assert_eq!(
        projected(&cycle()),
        ["a -> b []", "b -> a []", "app -> a []"]
    );
}

#[test]
fn projects_a_member_as_its_package_and_a_module_as_its_member() {
    let mut facts = Facts::new();
    let x = facts.package("x");
    let lib_main = facts.group("main", &[x], &[]);
    let lib = facts.module("lib");
    facts.on(lib, &[x]);
    let app_main = facts.group("main", &[lib], &[]);
    facts.member("app", &[app_main]);
    facts.member("lib", &[lib_main]);
    facts.state(
        "memberPackage",
        &[Stated::Word("lib"), Stated::Word("pkg:lib")],
    );
    assert_eq!(
        projected(&facts.finish()),
        ["pkg:lib -> x []", "x ->  []", "app -> pkg:lib []"]
    );
}

#[test]
fn projects_completeness_from_flags() {
    let mut facts = Facts::new();
    let b = facts.package("b");
    let a = facts.package("a");
    facts.on(a, &[b]);
    facts.flag(a, "unresolved");
    facts.flag(a, "incomplete");
    let c = facts.package("c");
    facts.flag(c, "unresolved");
    let main = facts.group("main", &[a, c], &[]);
    facts.flag(main, "unresolved");
    facts.member("app", &[main]);
    assert_eq!(
        projected(&facts.finish()),
        [
            "a -> b incomplete []",
            "b ->  []",
            "c -> ? unknown []",
            "app -> a,c unknown []",
        ]
    );
}

#[test]
fn projects_a_reading_through_its_replacements() {
    let mut facts = Facts::new();
    let c = facts.package("c");
    let d = facts.package("d");
    let b_on_c = facts.package("b");
    facts.on(b_on_c, &[c]);
    let b_on_d = facts.package("b");
    facts.on(b_on_d, &[d]);
    let a = facts.package("a");
    facts.on(a, &[b_on_c]);
    let main = facts.group("main", &[a], &[]);
    let test = facts.group("test", &[a], &[(b_on_c, b_on_d)]);
    facts.member("app", &[main, test]);
    assert_eq!(
        projected(&facts.finish()),
        [
            "a -> b []",
            "b -> c,d []",
            "c ->  []",
            "d ->  []",
            "app -> a []",
        ]
    );
}

#[test]
fn cuts_nothing_into_the_same_document() {
    for doc in [chain(), cycle()] {
        let cut = cut(&doc, 0, 0, &[], &mut unmetered()).expect("cut");
        assert_eq!(written(&cut.document), written(&doc));
        assert_eq!(cut.dropped, 0);
    }
}

#[test]
fn cuts_a_dependency_and_what_only_it_brings_in() {
    let cut = cut_out(&chain(), &["b"]);
    assert_eq!(breaks(&cut.document), Vec::new());
    assert_eq!(
        projected(&cut.document),
        ["a ->  []", "app -> a [app.toml]"]
    );
    assert_eq!((cut.dropped, cut.ambiguous), (1, 0));
    let words = cut.document.words();
    assert_eq!((words.find("b"), words.find("c")), (None, None));
    assert_eq!((cut.document.dependencies(), cut.document.groups()), (1, 1));
}

#[test]
fn cuts_out_of_a_cycle() {
    let cut = cut_out(&cycle(), &["b"]);
    assert_eq!(breaks(&cut.document), Vec::new());
    assert_eq!(projected(&cut.document), ["a ->  []", "app -> a []"]);
    let declared = facts_of(&cut.document, "declaredAt").len();
    assert_eq!((declared, cut.dropped), (1, 0));
}

#[test]
fn cuts_the_head_of_a_cycle_and_its_declaration() {
    let cut = cut_out(&cycle(), &["a"]);
    assert_eq!(breaks(&cut.document), Vec::new());
    assert_eq!(projected(&cut.document), ["app ->  []"]);
    assert_eq!(cut.dropped, 1);
}

#[test]
fn rewrites_a_written_dependency_to_its_counterpart() {
    let cut = cut_out(&chain(), &["c"]);
    assert_eq!(breaks(&cut.document), Vec::new());
    assert_eq!(
        projected(&cut.document),
        ["a -> b []", "b ->  [app.lock]", "app -> a [app.toml]"]
    );
    assert_eq!(cut.dropped, 0);
}

fn facts_of(doc: &Document, name: &str) -> Vec<Vec<u32>> {
    let predicate = doc.predicate(name).expect("declared");
    doc.graph(0)
        .relation(predicate)
        .map_or_else(Vec::new, |relation| rows(doc, relation))
}

fn text_of(doc: &Document, value: u32) -> String {
    match doc.values().get(value) {
        crate::facts::Value::Text(text) => text.to_string(),
        _ => panic!("value {value} is no string"),
    }
}

// Members x and y list one group: main uses b, which brings in a. Each use
// has a value naming it.
fn shared_group() -> Document {
    let mut facts = Facts::new();
    facts
        .builder
        .declare(
            "test.paths",
            &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .expect("declared");
    let a = facts.package("a");
    let b = facts.package("b");
    facts.on(b, &[a]);
    let main = facts.group("main", &[b], &[]);
    facts.member("x", &[main]);
    facts.member("y", &[main]);
    for key in ["x", "y"] {
        for (node, name) in [(a, "a"), (b, "b")] {
            facts.state(
                "test.paths",
                &[
                    Stated::Word(key),
                    Stated::Node(main),
                    Stated::Node(node),
                    Stated::Value(json!(format!("{key} {name}"))),
                ],
            );
        }
    }
    facts.finish()
}

#[test]
fn moves_the_values_of_kept_uses_and_drops_those_a_cut_takes_out() {
    let cut = cut_out(&shared_group(), &["a"]);
    let doc = &cut.document;
    assert_eq!(breaks(doc), Vec::new());
    let values: Vec<String> = facts_of(doc, "test.paths")
        .iter()
        .map(|tuple| text_of(doc, tuple[4]))
        .collect();
    assert_eq!(values, ["x b", "y b"]);
    assert_eq!((cut.dropped, cut.ambiguous), (2, 0));
}

#[test]
fn keeps_a_member_fact_on_a_dependency_its_groups_read_through_replacements() {
    let mut facts = Facts::new();
    let c = facts.package("c");
    let b = facts.package("b");
    let b_on_c = facts.package("b");
    facts.on(b_on_c, &[c]);
    let a = facts.package("a");
    facts.on(a, &[b]);
    let main = facts.group("main", &[a], &[]);
    let test = facts.group("test", &[a], &[(b, b_on_c)]);
    facts.member("app", &[main, test]);
    facts.state(
        "writtenAt",
        &[
            Stated::Word("app"),
            Stated::Node(a),
            Stated::Value(json!({"file": "app.lock"})),
        ],
    );
    let doc = facts.finish();
    assert_eq!(breaks(&doc), Vec::new());
    let cut = cut(&doc, 0, 0, &[], &mut unmetered()).expect("cut");
    assert_eq!(written(&cut.document), written(&doc));
    assert_eq!((cut.dropped, cut.ambiguous), (0, 0));
}

#[test]
fn cuts_one_workspace_and_leaves_another_sharing_its_nodes() {
    let mut facts = Facts::new();
    let b = facts.package("b");
    let a = facts.package("a");
    facts.on(a, &[b]);
    facts.on(b, &[a]);
    let main = facts.group("main", &[a], &[]);
    for workspace in 0..2 {
        facts.workspace = workspace;
        facts.member("app", &[main]);
        facts.state(
            "writtenAt",
            &[
                Stated::Word("app"),
                Stated::Node(b),
                Stated::Value(json!({"file": "app.lock"})),
            ],
        );
    }
    let doc = facts.finish();
    let cut = cut_out(&doc, &["b"]);
    assert_eq!(breaks(&cut.document), Vec::new());
    let projections = project(&cut.document, 0, &mut unmetered()).expect("projected");
    let shown: Vec<Vec<String>> = projections
        .iter()
        .map(|at| shown(&cut.document, at))
        .collect();
    assert_eq!(
        shown,
        [
            vec!["a ->  []", "app -> a []"],
            vec!["a -> b []", "b -> a [app.lock]", "app -> a []"],
        ]
    );
    assert_eq!((cut.dropped, cut.ambiguous), (1, 0));
}

fn defined_text(doc: &Document) -> String {
    written(doc)
        .lines()
        .take_while(|line| !line.starts_with("graph "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn graph_facts(doc: &Document, at: usize) -> Vec<String> {
    let text = written(doc);
    let mut graphs = text.split("\ngraph ").skip(1);
    let graph = graphs.nth(at).expect("a graph");
    graph.lines().skip(1).map(str::to_string).collect()
}

// Composing a cut with its document gives the document back where the cut
// states nothing the document does not: its facts are then the document's
// less the removed part.
fn composes_back(doc: &Document, cut: &Document) -> bool {
    let composed = crate::facts::compose(&[doc, cut], &mut unmetered()).expect("composed");
    if defined_text(&composed) != defined_text(doc) {
        return false;
    }
    let graphs = composed.graphs().len();
    let all: Vec<Vec<String>> = (0..graphs).map(|at| graph_facts(&composed, at)).collect();
    let within = |small: &[String], large: &[String]| small.iter().all(|fact| large.contains(fact));
    match all.as_slice() {
        [one] => *one == graph_facts(doc, 0),
        [x, y] => within(x, y) || within(y, x),
        _ => false,
    }
}

#[test]
fn composes_a_cut_of_an_unreached_dependency_back() {
    let mut facts = Facts::new();
    let a = facts.package("a");
    let b = facts.package("b");
    let main = facts.group("main", &[a], &[]);
    facts.member("app", &[main]);
    facts.state("unreached", &[Stated::Node(b)]);
    let doc = facts.finish();
    assert_eq!(breaks(&doc), Vec::new());
    let cut = cut_out(&doc, &["b"]);
    assert!(composes_back(&doc, &cut.document));
    let nothing = cut_out(&doc, &[]);
    assert!(composes_back(&doc, &nothing.document));
}

#[test]
fn composes_no_cut_back_that_changes_what_a_kept_dependency_brings_in() {
    let cut = cut_out(&chain(), &["b"]);
    assert!(!composes_back(&chain(), &cut.document));
}

#[test]
fn leaves_a_member_fact_on_a_dependency_its_groups_now_read_apart_unbound() {
    let mut facts = Facts::new();
    let w = facts.package("w");
    let y = facts.package("y");
    let y_on_w = facts.package("y");
    facts.on(y_on_w, &[w]);
    let x = facts.package("x");
    facts.on(x, &[y]);
    let main = facts.group("main", &[x], &[]);
    let test = facts.group("test", &[x], &[(y, y_on_w)]);
    facts.member("app", &[main, test]);
    facts.state(
        "writtenAt",
        &[
            Stated::Word("app"),
            Stated::Node(x),
            Stated::Value(json!({"file": "app.lock"})),
        ],
    );
    let doc = facts.finish();
    assert_eq!(breaks(&doc), Vec::new());
    let depends_on = doc.define(doc.predicate("dependsOn").expect("built-in"));
    let package = doc.define(doc.predicate("package").expect("built-in"));
    let y = doc.words().find("y").expect("a package");
    let parents: Vec<u32> = rows(&doc, depends_on).iter().map(|fact| fact[0]).collect();
    let y_on_w = rows(&doc, package)
        .into_iter()
        .find(|fact| fact[1] == y && parents.contains(&fact[0]))
        .map(|fact| fact[0])
        .expect("y on w");
    let cut = cut(&doc, 0, 0, &[y_on_w], &mut unmetered()).expect("cut");
    assert_eq!(breaks(&cut.document), Vec::new());
    let written_at = facts_of(&cut.document, "writtenAt").len();
    assert_eq!((written_at, cut.dropped, cut.ambiguous), (0, 1, 1));
    assert_eq!(
        projected(&cut.document),
        ["x -> y []", "y ->  []", "app -> x []"]
    );
}

#[test]
fn reads_nodes_alike_indexed_or_not_across_many_rows() {
    let mut facts = Facts::new();
    let names: Vec<String> = (0..300).map(|at| format!("p{at}")).collect();
    let dependencies: Vec<BNode> = names
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let node = facts.package(name);
            for extra in 0..at % 3 {
                let word = facts.word(&format!("{name}-{extra}"));
                facts.define("package", &[Term::Node(node), Term::Word(word)]);
            }
            if at % 5 == 1 {
                let word = facts.word(&format!("m{at}"));
                facts.define("module", &[Term::Node(node), Term::Word(word)]);
            }
            if at % 7 == 0 {
                facts.flag(node, "unresolved");
            }
            if at % 2 == 0 {
                facts.flag(node, "incomplete");
            }
            node
        })
        .collect();
    for (at, &parent) in dependencies.iter().enumerate() {
        let children: Vec<BNode> = (0..at % 5)
            .map(|step| dependencies[(at * 7 + step * 13) % dependencies.len()])
            .collect();
        facts.on(parent, &children);
    }
    let groups: Vec<BNode> = (0..90)
        .map(|at| {
            let direct: Vec<BNode> = (0..at % 4)
                .map(|step| dependencies[at * 3 + step])
                .collect();
            let replaced = [(dependencies[at], dependencies[at + 1])];
            facts.group(&format!("g{at}"), &direct, &replaced[..at % 2])
        })
        .collect();
    facts.member("app", &groups);
    let doc = facts.finish();
    let read = |indexed| Defined::of(&doc, indexed, &mut unmetered()).expect("read");
    let (plain, indexed) = (read(false), read(true));
    for node in 0..doc.dependencies() + doc.groups() + 2 {
        let read = |defined: &Defined<'_>| {
            let (froms, tos) = defined.replaced(node);
            [
                defined.packages(node).to_vec(),
                defined.modules(node).to_vec(),
                defined.children(node).to_vec(),
                defined.names(node).to_vec(),
                defined.direct(node).to_vec(),
                froms.to_vec(),
                tos.to_vec(),
                vec![defined.flags(node)],
            ]
        };
        assert_eq!(read(&indexed), read(&plain), "node {node}");
    }
}

#[test]
fn cuts_union_columns_by_each_term_s_own_sort() {
    let mut facts = Facts::new();
    let union = Union::of(&[Sort::Word, Sort::Dependency, Sort::Group]).expect("a union");
    facts
        .builder
        .declare(
            "test.seen",
            &[Sort::Workspace, Sort::Union(union)],
            None,
            &[],
        )
        .expect("declared");
    let c = facts.package("c");
    let b = facts.package("b");
    facts.on(b, &[c]);
    let a = facts.package("a");
    facts.on(a, &[b]);
    let main = facts.group("main", &[a], &[]);
    facts.member("app", &[main]);
    for term in [
        Stated::Word("note"),
        Stated::Node(a),
        Stated::Node(b),
        Stated::Node(c),
        Stated::Node(main),
    ] {
        facts.state("test.seen", &[term]);
    }
    let cut = cut_out(&facts.finish(), &["b"]);
    let doc = &cut.document;
    let named = |predicate: &str, node: u32| {
        let relation = doc.define(doc.predicate(predicate).expect("built-in"));
        let fact = rows(doc, relation)
            .into_iter()
            .find(|fact| fact[0] == node)
            .expect("named");
        doc.words().get(fact[1]).to_string()
    };
    let seen: Vec<String> = facts_of(doc, "test.seen")
        .into_iter()
        .map(|fact| match Sort::Union(union).split(fact[1]) {
            (Sort::Word, word) => format!("word {}", doc.words().get(word)),
            (Sort::Dependency, node) => format!("dependency {}", named("package", node)),
            (Sort::Group, group) => {
                format!("group {}", named("name", doc.dependencies() + group))
            }
            (sort, _) => panic!("{sort:?}"),
        })
        .collect();
    assert_eq!(seen, ["dependency a", "group main", "word note"]);
    assert_eq!((cut.dropped, cut.ambiguous), (2, 0));
}
