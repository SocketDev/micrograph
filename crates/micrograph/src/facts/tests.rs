use serde_json::json;

use std::collections::BTreeSet;

use crate::facts::predicates::{
    DEPENDS_ON, DIRECT, GROUP, MEMBER, NAME, PACKAGE, REPLACED, ROOT, UNREACHED, UNRESOLVED,
    WRITTEN_AT,
};
use crate::facts::{BNode, Builder, Document, Sort, Term, Value, Values};
use crate::testing::Random;
use crate::work::unmetered;

fn package(builder: &mut Builder, name: &str) -> BNode {
    let node = builder.dependency().unwrap();
    let word = builder.word(name).unwrap();
    builder
        .define(PACKAGE, &[Term::Node(node), Term::Word(word)])
        .unwrap();
    node
}

fn edge(builder: &mut Builder, from: BNode, to: BNode) {
    builder
        .define(DEPENDS_ON, &[Term::Node(from), Term::Node(to)])
        .unwrap();
}

fn rows(document: &Document, predicate: u32) -> Vec<Vec<u32>> {
    let mut rows = Vec::new();
    document.each_fact(document.define(predicate), |tuple| {
        rows.push(tuple.to_vec())
    });
    rows
}

#[test]
fn nodes_with_equal_identifying_facts_are_one() {
    let mut builder = Builder::new(&mut unmetered());
    let a = package(&mut builder, "a");
    let b = package(&mut builder, "b");
    edge(&mut builder, a, b);
    let again_a = package(&mut builder, "a");
    let again_b = package(&mut builder, "b");
    edge(&mut builder, again_a, again_b);
    let lone_a = package(&mut builder, "a");
    let document = builder.finish(&mut unmetered()).unwrap();
    assert_eq!(document.dependencies(), 3);
    assert_eq!(rows(&document, PACKAGE), [[0, 0], [1, 0], [2, 1]]);
    assert_eq!(rows(&document, DEPENDS_ON), [[1, 2]]);
    let _ = lone_a;
}

#[test]
fn cycles_merge_by_refinement() {
    let mut builder = Builder::new(&mut unmetered());
    let mut cycle = || {
        let x = package(&mut builder, "x");
        let y = package(&mut builder, "y");
        edge(&mut builder, x, y);
        edge(&mut builder, y, x);
    };
    cycle();
    cycle();
    let document = builder.finish(&mut unmetered()).unwrap();
    assert_eq!(document.dependencies(), 2);
    assert_eq!(rows(&document, DEPENDS_ON), [[0, 1], [1, 0]]);
}

// §6 by its rounds: each keeps the order and splits a class by its children's ranks.
fn rounds(firsts: &[u32], children: &[Vec<usize>]) -> Vec<u32> {
    let rank_of = |keys: &[(u32, Vec<u32>)]| {
        let mut sorted: Vec<&(u32, Vec<u32>)> = keys.iter().collect();
        sorted.sort();
        sorted.dedup();
        keys.iter()
            .map(|key| sorted.binary_search(&key).unwrap() as u32)
            .collect::<Vec<u32>>()
    };
    let mut rank = rank_of(
        &firsts
            .iter()
            .map(|&first| (first, Vec::new()))
            .collect::<Vec<_>>(),
    );
    loop {
        let keys: Vec<(u32, Vec<u32>)> = (0..firsts.len())
            .map(|node| {
                let mut below: Vec<u32> = children[node].iter().map(|&child| rank[child]).collect();
                below.sort_unstable();
                below.dedup();
                (rank[node], below)
            })
            .collect();
        let next = rank_of(&keys);
        if next.iter().max() == rank.iter().max() {
            return next;
        }
        rank = next;
    }
}

#[test]
fn numbering_follows_the_rounds_of_section_6() {
    let mut random = Random(7);
    for _ in 0..300 {
        let size = 1 + random.index(12);
        let firsts: Vec<u32> = (0..size).map(|_| random.below(3) as u32).collect();
        let children: Vec<Vec<usize>> = (0..size)
            .map(|_| (0..random.index(3)).map(|_| random.index(size)).collect())
            .collect();
        let mut builder = Builder::new(&mut unmetered());
        let nodes: Vec<BNode> = firsts
            .iter()
            .map(|first| package(&mut builder, &first.to_string()))
            .collect();
        for (node, below) in children.iter().enumerate() {
            for &child in below {
                edge(&mut builder, nodes[node], nodes[child]);
            }
        }
        let document = builder.finish(&mut unmetered()).unwrap();
        let expected = rounds(&firsts, &children);
        let packages = rows(&document, PACKAGE);
        for (node, first) in firsts.iter().enumerate() {
            let word = document.words().find(&first.to_string()).unwrap();
            assert!(packages.contains(&vec![expected[node], word]));
        }
        assert_eq!(document.dependencies(), expected.iter().max().unwrap() + 1);
    }
}

#[test]
fn groups_rank_after_their_dependencies() {
    let mut builder = Builder::new(&mut unmetered());
    let a = package(&mut builder, "a");
    let b = package(&mut builder, "b");
    let mut group = |direct: BNode, name: &str| {
        let group = builder.group().unwrap();
        let name = builder.word(name).unwrap();
        builder
            .define(NAME, &[Term::Node(group), Term::Word(name)])
            .unwrap();
        builder
            .define(DIRECT, &[Term::Node(group), Term::Node(direct)])
            .unwrap();
        group
    };
    group(b, "main");
    group(a, "main");
    group(a, "main");
    let document = builder.finish(&mut unmetered()).unwrap();
    assert_eq!(document.dependencies(), 2);
    assert_eq!(document.groups(), 2);
    assert_eq!(rows(&document, DIRECT), [[2, 0], [3, 1]]);
}

#[test]
fn open_lists_are_identifying() {
    let mut builder = Builder::new(&mut unmetered());
    let open = package(&mut builder, "a");
    package(&mut builder, "a");
    builder.define(UNRESOLVED, &[Term::Node(open)]).unwrap();
    let document = builder.finish(&mut unmetered()).unwrap();
    assert_eq!(document.dependencies(), 2);
    assert_eq!(rows(&document, UNRESOLVED), [[2]]);
}

#[test]
fn graphs_hold_sets_and_number_workspaces_by_their_facts() {
    let mut builder = Builder::new(&mut unmetered());
    let (first, second) = (builder.word("b").unwrap(), builder.word("a").unwrap());
    let mut graph = builder.graph();
    let one = graph.workspace();
    let two = graph.workspace();
    graph
        .state(ROOT, &[Term::Workspace(one), Term::Word(first)])
        .unwrap();
    graph
        .state(ROOT, &[Term::Workspace(two), Term::Word(second)])
        .unwrap();
    graph
        .state(MEMBER, &[Term::Workspace(two), Term::Word(second)])
        .unwrap();
    graph
        .state(MEMBER, &[Term::Workspace(two), Term::Word(second)])
        .unwrap();
    let at = graph.at();
    let mut again = builder.graph_at(at);
    assert_eq!(again.workspace(), 2);
    let document = builder.finish(&mut unmetered()).unwrap();
    let graph = document.graph(0);
    assert_eq!(graph.workspaces(), 2);
    let members = graph.relation(MEMBER).unwrap();
    assert_eq!(members.len(), 1);
    let roots = graph.relation(ROOT).unwrap();
    assert_eq!(roots.stated().column(1).to_vec(), [0, 1]);
    assert_eq!(
        members.stated().column(0).get(0),
        roots.stated().column(0).get(0)
    );
    assert!(graph.relation(GROUP).is_none());
}

#[test]
fn sorts_and_value_types_are_checked() {
    let mut builder = Builder::new(&mut unmetered());
    let word = builder.word("key").unwrap();
    let node = package(&mut builder, "a");
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    let good = json!({"file": "pom.xml", "start": 3});
    let bad = json!({"file": "pom.xml", "start": -3});
    let written = |location| {
        [
            Term::Workspace(workspace),
            Term::Word(word),
            Term::Node(node),
            Term::Value(location),
        ]
    };
    graph.state(WRITTEN_AT, &written(&good)).unwrap();
    assert!(graph.state(WRITTEN_AT, &written(&bad)).is_err());
    assert!(
        graph
            .state(ROOT, &[Term::Workspace(9), Term::Word(word)])
            .is_err()
    );
    assert!(
        graph
            .state(ROOT, &[Term::Word(word), Term::Workspace(workspace)])
            .is_err()
    );
    assert!(
        builder
            .define(ROOT, &[Term::Workspace(0), Term::Word(word)])
            .is_err()
    );
}

#[test]
fn a_natural_term_is_exact_and_only_natural() {
    let mut builder = Builder::new(&mut unmetered());
    let declare = |builder: &mut Builder, name: &str, value_type| {
        builder
            .declare(name, &[Sort::Workspace], Some(&value_type), &[])
            .unwrap()
    };
    let count = declare(&mut builder, "test.count", json!({"type": "natural"}));
    let note = declare(&mut builder, "test.note", json!({"type": "json"}));
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    let huge = u128::MAX;
    graph
        .state(count, &[Term::Workspace(workspace), Term::Natural(huge)])
        .unwrap();
    assert!(
        graph
            .state(note, &[Term::Workspace(workspace), Term::Natural(1)])
            .is_err()
    );
    let document = builder.finish(&mut unmetered()).unwrap();
    let relation = document.graph(0).relation(count).unwrap();
    let value = relation.stated().column(1).get(0);
    assert_eq!(document.values().canonical(value), huge.to_string());
}

#[test]
fn values_are_exact_and_canonical() {
    let mut builder = Builder::new(&mut unmetered());
    let note = builder
        .declare(
            "test.note",
            &[Sort::Workspace],
            Some(&json!({"type": "json"})),
            &[],
        )
        .unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    let large = json!({"b": 18446744073709551615u64, "a": [1.5, "x"]});
    graph
        .state(note, &[Term::Workspace(workspace), Term::Value(&large)])
        .unwrap();
    graph
        .state(note, &[Term::Workspace(workspace), Term::Value(&json!(2))])
        .unwrap();
    let document = builder.finish(&mut unmetered()).unwrap();
    let relation = document.graph(0).relation(note).unwrap();
    let texts: Vec<String> = relation
        .stated()
        .column(1)
        .iter()
        .map(|value| document.values().canonical(value))
        .collect();
    assert_eq!(texts, ["2", r#"{"a":[1.5,"x"],"b":18446744073709551615}"#]);
    let Value::Object(object) = document.values().get(relation.stated().column(1).get(1)) else {
        panic!("an object");
    };
    assert!(matches!(
        object.get("b"),
        Some(Value::Number("18446744073709551615"))
    ));
}

#[test]
fn declarations_are_one_per_signature() {
    let mut builder = Builder::new(&mut unmetered());
    let score = builder
        .declare_type("score", &json!({"type": "natural"}), &[])
        .unwrap();
    let other_score = builder
        .declare_type("score", &json!({"type": "string"}), &[])
        .unwrap();
    assert_ne!(score, other_score);
    let reference = json!({"ref": "score"});
    let first = builder
        .declare("test.score", &[Sort::Word], Some(&reference), &[score])
        .unwrap();
    let same = builder
        .declare("test.score", &[Sort::Word], Some(&reference), &[score])
        .unwrap();
    let other = builder
        .declare(
            "test.score",
            &[Sort::Word],
            Some(&reference),
            &[other_score],
        )
        .unwrap();
    assert!(
        builder
            .declare(
                "test.score",
                &[Sort::Word],
                Some(&reference),
                &[score, other_score]
            )
            .is_err()
    );
    assert_eq!(first, same);
    assert_ne!(first, other);
    assert!(builder.declare("a/b", &[Sort::Word], None, &[]).is_err());
    assert!(
        builder
            .declare("test.missing", &[Sort::Word], Some(&reference), &[])
            .is_err()
    );
}

#[test]
fn stored_values_and_predicates_carry_over() {
    let mut builder = Builder::new(&mut unmetered());
    let note = builder
        .declare(
            "test.note",
            &[Sort::Word],
            Some(&json!({"type": "list", "items": {"type": "string"}})),
            &[],
        )
        .unwrap();
    let word = builder.word("w").unwrap();
    builder
        .graph()
        .state(note, &[Term::Word(word), Term::Value(&json!(["x", "y"]))])
        .unwrap();
    let first = builder.finish(&mut unmetered()).unwrap();
    let value = first
        .graph(0)
        .relation(note)
        .unwrap()
        .stated()
        .column(1)
        .get(0);

    let mut builder = Builder::new(&mut unmetered());
    let again = builder.declare_from(&first, note).unwrap();
    assert_eq!(builder.declare_from(&first, ROOT).unwrap(), ROOT);
    let word = builder.word("w").unwrap();
    builder
        .graph()
        .state(again, &[Term::Word(word), Term::Stored(&first, value)])
        .unwrap();
    let second = builder.finish(&mut unmetered()).unwrap();
    let copied = second
        .graph(0)
        .relation(again)
        .unwrap()
        .stated()
        .column(1)
        .get(0);
    assert_eq!(second.values().canonical(copied), r#"["x","y"]"#);
}

#[test]
fn a_held_value_states_what_the_value_itself_states() {
    let value = json!({"file": "package-lock.json", "lines": [1, 2.5, -3], "ok": true});
    let mut held = Values::default();
    let id = held.json(&value);
    let documents: Vec<Vec<u8>> = [Term::Value(&value), Term::Held(&held, id)]
        .into_iter()
        .map(|term| {
            let mut builder = Builder::new(&mut unmetered());
            let note = builder
                .declare(
                    "test.note",
                    &[Sort::Word],
                    Some(&json!({"type": "json"})),
                    &[],
                )
                .unwrap();
            let word = builder.word("w").unwrap();
            builder
                .graph()
                .state(note, &[Term::Word(word), term])
                .unwrap();
            text_of(&builder.finish(&mut unmetered()).unwrap())
        })
        .collect();
    assert_eq!(documents[0], documents[1]);
}

#[test]
fn numbering_maps_what_was_staged() {
    let mut builder = Builder::new(&mut unmetered());
    let b = package(&mut builder, "b");
    let a = package(&mut builder, "a");
    let group = builder.group().unwrap();
    let main = builder.word("main").unwrap();
    builder
        .define(NAME, &[Term::Node(group), Term::Word(main)])
        .unwrap();
    let mut graph = builder.graph();
    let later = graph.workspace();
    let earlier = graph.workspace();
    graph
        .state(ROOT, &[Term::Workspace(later), Term::Word(main)])
        .unwrap();
    let key = builder.word("key").unwrap();
    builder
        .graph_at(0)
        .state(MEMBER, &[Term::Workspace(earlier), Term::Word(key)])
        .unwrap();
    let (document, numbering) = builder.finish_numbered(&mut unmetered()).unwrap();
    assert_eq!(numbering.graphs, [Some(0)]);
    assert_eq!(numbering.workspaces, [vec![Some(1), Some(0)]]);
    assert_eq!(numbering.nodes, [Some(1), Some(0), Some(2)]);
    assert_eq!(document.dependencies(), 2);
    let _ = (a, b);
}

#[test]
fn repeated_and_reordered_edges_number_alike() {
    let build = |repeat: bool| {
        let mut builder = Builder::new(&mut unmetered());
        let a = package(&mut builder, "a");
        let b = package(&mut builder, "b");
        let p = package(&mut builder, "p");
        let q = package(&mut builder, "p");
        edge(&mut builder, p, a);
        edge(&mut builder, p, b);
        if repeat {
            edge(&mut builder, q, b);
            edge(&mut builder, q, a);
        }
        edge(&mut builder, q, a);
        edge(&mut builder, q, b);
        builder.finish(&mut unmetered()).unwrap()
    };
    let (once, repeated) = (build(false), build(true));
    assert_eq!(once.dependencies(), 3);
    assert_eq!(repeated.dependencies(), 3);
    assert_eq!(rows(&once, DEPENDS_ON), rows(&repeated, DEPENDS_ON));
}

#[test]
fn equal_graphs_are_one() {
    let mut builder = Builder::new(&mut unmetered());
    let main = builder.word("main").unwrap();
    let other = builder.word("other").unwrap();
    for key in [main, other, main] {
        let mut graph = builder.graph();
        let workspace = graph.workspace();
        graph
            .state(ROOT, &[Term::Workspace(workspace), Term::Word(key)])
            .unwrap();
    }
    let (document, numbering) = builder.finish_numbered(&mut unmetered()).unwrap();
    assert_eq!(document.graphs().len(), 2);
    assert_eq!(numbering.graphs[0], numbering.graphs[2]);
    assert_ne!(numbering.graphs[0], numbering.graphs[1]);
}

fn shape(document: &Document) -> String {
    let mut graphs: Vec<String> = document
        .graphs()
        .map(|graph| {
            let relations: Vec<String> = graph
                .relations()
                .map(|(predicate, relation)| {
                    let mut tuples: Vec<Vec<u32>> = Vec::new();
                    document.each_fact(relation, |tuple| tuples.push(tuple.to_vec()));
                    tuples.sort();
                    format!("{predicate}{tuples:?}")
                })
                .collect();
            format!("{}{relations:?}", graph.workspaces())
        })
        .collect();
    graphs.sort();
    let define: Vec<Vec<Vec<u32>>> = (0..document.predicates().len() as u32)
        .map(|predicate| rows(document, predicate))
        .collect();
    let words: Vec<&str> = document.words().iter().collect();
    let values: Vec<String> = (0..document.values().len() as u32)
        .map(|value| document.values().canonical(value))
        .collect();
    format!("{words:?}{define:?}{graphs:?}{values:?}")
}

fn producer(tool: &str, child: &str, note: &str) -> Document {
    let mut builder = Builder::new(&mut unmetered());
    let parent = package(&mut builder, "parent");
    let child = package(&mut builder, child);
    edge(&mut builder, parent, child);
    let declared = builder
        .declare(
            "test.note",
            &[Sort::Workspace],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let tool = builder.word(tool).unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(crate::facts::predicates::TOOL, &[Term::Word(tool)])
        .unwrap();
    graph
        .state(
            declared,
            &[Term::Workspace(workspace), Term::Value(&json!(note))],
        )
        .unwrap();
    builder.finish(&mut unmetered()).unwrap()
}

#[test]
fn composition_is_a_union() {
    let (x, y, z) = (
        producer("one", "child", "x"),
        producer("two", "child", "y"),
        producer("one", "other", "x"),
    );
    let compose =
        |documents: &[&Document]| crate::facts::compose(documents, &mut unmetered()).unwrap();
    let xy = compose(&[&x, &y]);
    assert_eq!(xy.dependencies(), 2);
    assert_eq!(xy.graphs().len(), 2);
    assert_eq!(shape(&compose(&[&x, &x])), shape(&compose(&[&x])));
    assert_eq!(shape(&xy), shape(&compose(&[&y, &x])));
    assert_eq!(
        shape(&compose(&[&compose(&[&x, &y]), &z])),
        shape(&compose(&[&x, &compose(&[&y, &z])]))
    );
    assert_eq!(compose(&[&x, &z]).dependencies(), 4);
}

#[test]
fn built_ins_cover_the_three_registries() {
    let builder = Builder::new(&mut unmetered());
    let names: Vec<&str> = builder.predicates().iter().map(|p| &*p.name).collect();
    assert_eq!(
        names[crate::facts::predicates::GENERATED_BY as usize],
        "generatedBy"
    );
    assert_eq!(
        names[crate::facts::predicates::DECLARED_AT as usize],
        "declaredAt"
    );
    assert_eq!(names[WRITTEN_AT as usize], "writtenAt");
    let mime = builder.predicate("cyclonedx.mime-type").unwrap();
    assert!(matches!(
        &*builder.predicates()[mime as usize].columns,
        [Sort::Word, Sort::Value(_)]
    ));
    assert!(builder.predicate("spdx.relationships").is_some());
    assert!(builder.predicates().iter().all(|p| p.built_in));
}

#[test]
fn what_no_fact_names_takes_no_number() {
    let mut builder = Builder::new(&mut unmetered());
    builder.dependency().unwrap();
    builder.group().unwrap();
    builder.word("unused").unwrap();
    let a = package(&mut builder, "a");
    let (document, numbering) = builder.finish_numbered(&mut unmetered()).unwrap();
    assert_eq!(document.dependencies(), 1);
    assert_eq!(document.groups(), 0);
    assert_eq!(document.words().len(), 1);
    assert_eq!(numbering.nodes, [None, Some(0), None]);
    let _ = a;
}

#[test]
fn an_unnamed_group_after_a_dependency_finishes() {
    let mut builder = Builder::new(&mut unmetered());
    package(&mut builder, "a");
    builder.group().unwrap();
    let (document, numbering) = builder.finish_numbered(&mut unmetered()).unwrap();
    assert_eq!(numbering.nodes, [Some(0), None]);
    assert_eq!(document.groups(), 0);
}

struct Uses {
    document: Document,
    stated: Vec<BTreeSet<String>>,
}

fn reach_of(
    group: usize,
    direct: &[Vec<usize>],
    replaced: &[Vec<(usize, usize)>],
    children: &[Vec<usize>],
) -> BTreeSet<usize> {
    let mut seen = BTreeSet::new();
    let mut stack = Vec::new();
    let push = |node: usize, seen: &mut BTreeSet<usize>, stack: &mut Vec<usize>| {
        let targets: Vec<usize> = replaced[group]
            .iter()
            .filter(|(from, _)| *from == node)
            .map(|(_, to)| *to)
            .collect();
        for target in if targets.is_empty() {
            vec![node]
        } else {
            targets
        } {
            if seen.insert(target) {
                stack.push(target);
            }
        }
    };
    for &node in &direct[group] {
        push(node, &mut seen, &mut stack);
    }
    while let Some(node) = stack.pop() {
        for &child in &children[node] {
            push(child, &mut seen, &mut stack);
        }
    }
    seen
}

fn uses(seed: u64) -> Uses {
    uses_stated(seed, false)
}

/// With `every`, each fact stated for every value of a covered column is
/// stated once, as `Term::Every`.
fn uses_stated(seed: u64, every_term: bool) -> Uses {
    let mut random = Random(seed);
    let mut builder = Builder::new(&mut unmetered());
    let count = 3 + random.index(8);
    let nodes: Vec<BNode> = (0..count)
        .map(|at| package(&mut builder, &format!("p{at}")))
        .collect();
    let mut children = vec![Vec::new(); count];
    for (from, list) in children.iter_mut().enumerate() {
        for to in 0..count {
            if random.below(4) == 0 {
                list.push(to);
                edge(&mut builder, nodes[from], nodes[to]);
            }
        }
    }
    let groups = 1 + random.index(4);
    let mut direct = vec![Vec::new(); groups];
    let mut replaced = vec![Vec::new(); groups];
    let group_nodes: Vec<BNode> = (0..groups)
        .map(|at| {
            let group = builder.group().unwrap();
            let name = builder.word(&format!("g{at}")).unwrap();
            builder
                .define(NAME, &[Term::Node(group), Term::Word(name)])
                .unwrap();
            for _ in 0..1 + random.index(2) {
                let node = random.index(count);
                direct[at].push(node);
                builder
                    .define(DIRECT, &[Term::Node(group), Term::Node(nodes[node])])
                    .unwrap();
            }
            if random.below(3) == 0 {
                let (from, to) = (random.index(count), random.index(count));
                replaced[at].push((from, to));
                builder
                    .define(
                        REPLACED,
                        &[
                            Term::Node(group),
                            Term::Node(nodes[from]),
                            Term::Node(nodes[to]),
                        ],
                    )
                    .unwrap();
            }
            group
        })
        .collect();
    let used = builder
        .declare(
            "test.use",
            &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let written = builder
        .declare(
            "test.at",
            &[Sort::Workspace, Sort::Word, Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let keys = [builder.word("k0").unwrap(), builder.word("k1").unwrap()];
    let mut stated = Vec::new();
    for _ in 0..1 + random.index(2) {
        let mut facts = BTreeSet::new();
        let mut graph = builder.graph();
        let workspace = graph.workspace();
        let mut reached = vec![BTreeSet::new(); keys.len()];
        for (key, &word) in keys.iter().enumerate() {
            for (group, &group_node) in group_nodes.iter().enumerate() {
                if random.below(2) == 0 {
                    graph
                        .state(
                            GROUP,
                            &[
                                Term::Workspace(workspace),
                                Term::Word(word),
                                Term::Node(group_node),
                            ],
                        )
                        .unwrap();
                    reached[key].extend(reach_of(group, &direct, &replaced, &children));
                }
            }
        }
        for (node, &dependency) in nodes.iter().enumerate() {
            for value in ["x", "y"] {
                let every = random.below(2) == 0;
                if every_term && every && reached.iter().any(|reached| reached.contains(&node)) {
                    graph
                        .state(
                            written,
                            &[
                                Term::Workspace(workspace),
                                Term::Every,
                                Term::Node(dependency),
                                Term::Value(&json!(value)),
                            ],
                        )
                        .unwrap();
                }
                for (key, &word) in keys.iter().enumerate() {
                    let state = if reached[key].contains(&node) {
                        if every_term && every {
                            facts.insert(format!("at k{key} p{node} {value}"));
                            continue;
                        }
                        every || random.below(2) == 0
                    } else {
                        random.below(5) == 0
                    };
                    if state {
                        graph
                            .state(
                                written,
                                &[
                                    Term::Workspace(workspace),
                                    Term::Word(word),
                                    Term::Node(dependency),
                                    Term::Value(&json!(value)),
                                ],
                            )
                            .unwrap();
                        facts.insert(format!("at k{key} p{node} {value}"));
                    }
                }
            }
        }
        for (key, &word) in keys.iter().enumerate() {
            for (group, &group_node) in group_nodes.iter().enumerate() {
                let reach = reach_of(group, &direct, &replaced, &children);
                for value in ["a", "b", "c"] {
                    let every = random.below(2) == 0;
                    if every_term && every {
                        graph
                            .state(
                                used,
                                &[
                                    Term::Workspace(workspace),
                                    Term::Word(word),
                                    Term::Node(group_node),
                                    Term::Every,
                                    Term::Value(&json!(value)),
                                ],
                            )
                            .unwrap();
                    }
                    for (node, &dependency) in nodes.iter().enumerate() {
                        let state = if reach.contains(&node) {
                            if every_term && every {
                                facts.insert(format!("k{key} g{group} p{node} {value}"));
                                continue;
                            }
                            every || random.below(2) == 0
                        } else {
                            random.below(5) == 0
                        };
                        if state {
                            graph
                                .state(
                                    used,
                                    &[
                                        Term::Workspace(workspace),
                                        Term::Word(word),
                                        Term::Node(group_node),
                                        Term::Node(dependency),
                                        Term::Value(&json!(value)),
                                    ],
                                )
                                .unwrap();
                            facts.insert(format!("k{key} g{group} p{node} {value}"));
                        }
                    }
                }
            }
        }
        stated.push(facts);
    }
    Uses {
        document: builder.finish(&mut unmetered()).unwrap(),
        stated,
    }
}

fn use_facts(document: &Document) -> Vec<BTreeSet<String>> {
    let names = |predicate| {
        let mut names = std::collections::HashMap::new();
        document.each_fact(document.define(predicate), |tuple| {
            names.insert(tuple[0], document.words().get(tuple[1]).to_string());
        });
        names
    };
    let (packages, groups) = (names(PACKAGE), names(NAME));
    let used = document.predicate("test.use").unwrap();
    let written = document.predicate("test.at").unwrap();
    document
        .graphs()
        .map(|graph| {
            let mut facts = BTreeSet::new();
            if let Some(relation) = graph.relation(written) {
                document.each_fact(relation, |tuple| {
                    let Value::Text(value) = document.values().get(tuple[3]) else {
                        panic!("a string");
                    };
                    facts.insert(format!(
                        "at {} {} {value}",
                        document.words().get(tuple[1]),
                        packages[&tuple[2]]
                    ));
                });
            }
            if let Some(relation) = graph.relation(used) {
                document.each_fact(relation, |tuple| {
                    let Value::Text(value) = document.values().get(tuple[4]) else {
                        panic!("a string");
                    };
                    facts.insert(format!(
                        "{} {} {} {value}",
                        document.words().get(tuple[1]),
                        groups[&tuple[2]],
                        packages[&tuple[3]]
                    ));
                });
            }
            facts
        })
        .collect()
}

#[test]
fn covered_facts_expand_to_exactly_the_facts_stated() {
    let (mut covered, mut kept) = (BTreeSet::new(), 0);
    for seed in 1..200 {
        let x = uses(seed);
        assert_eq!(use_facts(&x.document), x.stated, "seed {seed}");
        let mut text = Vec::new();
        x.document.write(&mut text, &mut unmetered()).unwrap();
        let read = Document::read(&text, &mut unmetered()).unwrap();
        let (mut written, mut stated) = (use_facts(&read), x.stated.clone());
        written.sort();
        stated.sort();
        assert_eq!(written, stated, "seed {seed}");
        for graph in x.document.graphs() {
            for (_, relation) in graph.relations() {
                if let Some(cover) = relation.covered().filter(|cover| !cover.tuples.is_empty()) {
                    covered.insert(format!("{:?}", cover.universe));
                }
                kept += relation.stated().len();
            }
        }
        let y = uses(seed + 1000);
        let composed =
            crate::facts::compose(&[&x.document, &y.document, &x.document], &mut unmetered())
                .unwrap();
        assert_eq!(
            composed.graphs().len(),
            x.document.graphs().len() + y.document.graphs().len(),
            "seed {seed}"
        );
        let mut expected: Vec<_> = x.stated.iter().chain(&y.stated).cloned().collect();
        let mut found = use_facts(&composed);
        expected.sort();
        expected.dedup();
        found.sort();
        assert_eq!(found, expected, "seed {seed}");
    }
    assert_eq!(covered.len(), 2, "{covered:?}");
    assert!(kept > 0);
}

#[test]
fn covering_looks_no_further_than_the_facts() {
    let mut builder = Builder::new(&mut unmetered());
    let chain: Vec<BNode> = (0..2000)
        .map(|at| package(&mut builder, &format!("p{at}")))
        .collect();
    for pair in chain.windows(2) {
        edge(&mut builder, pair[0], pair[1]);
    }
    let group = builder.group().unwrap();
    let name = builder.word("g").unwrap();
    builder
        .define(NAME, &[Term::Node(group), Term::Word(name)])
        .unwrap();
    builder
        .define(DIRECT, &[Term::Node(group), Term::Node(chain[0])])
        .unwrap();
    let used = builder
        .declare(
            "test.use",
            &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let written = builder
        .declare(
            "test.at",
            &[Sort::Workspace, Sort::Word, Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let key = builder.word("k").unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(
            GROUP,
            &[
                Term::Workspace(workspace),
                Term::Word(key),
                Term::Node(group),
            ],
        )
        .unwrap();
    for at in [0, 1999] {
        graph
            .state(
                used,
                &[
                    Term::Workspace(workspace),
                    Term::Word(key),
                    Term::Node(group),
                    Term::Node(chain[at]),
                    Term::Value(&json!("x")),
                ],
            )
            .unwrap();
        graph
            .state(
                written,
                &[
                    Term::Workspace(workspace),
                    Term::Word(key),
                    Term::Node(chain[at]),
                    Term::Value(&json!("x")),
                ],
            )
            .unwrap();
    }
    let document = builder.finish(&mut unmetered()).unwrap();
    for predicate in [used, written] {
        let relation = document.graph(0).relation(predicate).unwrap();
        assert!(relation.covered().is_none());
        assert_eq!(relation.stated().len(), 2);
    }
}

type GroupRecord = (&'static str, Vec<usize>, Vec<(usize, usize)>);

struct Records {
    dependencies: Vec<(&'static str, Vec<usize>)>,
    groups: Vec<GroupRecord>,
    unreached: Vec<usize>,
}

fn stated(records: &Records, order: &[usize]) -> Document {
    let mut builder = Builder::new(&mut unmetered());
    let mut nodes = vec![None; records.dependencies.len()];
    for &at in order {
        nodes[at] = Some(package(&mut builder, records.dependencies[at].0));
    }
    let node = |at: usize| nodes[at].unwrap();
    for &at in order.iter().rev() {
        for &child in &records.dependencies[at].1 {
            edge(&mut builder, node(at), node(child));
        }
    }
    let mut groups = Vec::new();
    for (name, direct, replaced) in &records.groups {
        let group = builder.group().unwrap();
        let name = builder.word(name).unwrap();
        builder
            .define(NAME, &[Term::Node(group), Term::Word(name)])
            .unwrap();
        for &at in direct {
            builder
                .define(DIRECT, &[Term::Node(group), Term::Node(node(at))])
                .unwrap();
        }
        for &(from, to) in replaced {
            builder
                .define(
                    REPLACED,
                    &[
                        Term::Node(group),
                        Term::Node(node(from)),
                        Term::Node(node(to)),
                    ],
                )
                .unwrap();
        }
        groups.push(group);
    }
    let key = builder.word("m").unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(ROOT, &[Term::Workspace(workspace), Term::Word(key)])
        .unwrap();
    graph
        .state(MEMBER, &[Term::Workspace(workspace), Term::Word(key)])
        .unwrap();
    for &group in &groups {
        graph
            .state(
                GROUP,
                &[
                    Term::Workspace(workspace),
                    Term::Word(key),
                    Term::Node(group),
                ],
            )
            .unwrap();
    }
    for &at in &records.unreached {
        graph
            .state(
                UNREACHED,
                &[Term::Workspace(workspace), Term::Node(node(at))],
            )
            .unwrap();
    }
    builder.finish(&mut unmetered()).unwrap()
}

fn alike_classes(records: &Records) -> Vec<usize> {
    let packages: BTreeSet<&str> = records.dependencies.iter().map(|(name, _)| *name).collect();
    let mut keys: Vec<(usize, BTreeSet<usize>)> = records
        .dependencies
        .iter()
        .map(|(name, _)| {
            (
                packages.iter().position(|known| known == name).unwrap(),
                BTreeSet::new(),
            )
        })
        .collect();
    let mut class: Vec<usize> = Vec::new();
    loop {
        let distinct: BTreeSet<&(usize, BTreeSet<usize>)> = keys.iter().collect();
        let next: Vec<usize> = keys
            .iter()
            .map(|key| distinct.iter().position(|known| *known == key).unwrap())
            .collect();
        if next == class {
            return class;
        }
        class = next;
        keys = records
            .dependencies
            .iter()
            .enumerate()
            .map(|(at, (_, children))| {
                (
                    class[at],
                    children.iter().map(|&child| class[child]).collect(),
                )
            })
            .collect();
    }
}

fn text_of(document: &Document) -> Vec<u8> {
    let mut text = Vec::new();
    crate::facts::codec::write(document, &mut text, &mut unmetered()).unwrap();
    text
}

fn loads_merging_alike(records: &Records, random: &mut Random) -> Document {
    let count = records.dependencies.len();
    let mut order: Vec<usize> = (0..count).collect();
    let document = stated(records, &order);
    for at in (1..count).rev() {
        order.swap(at, random.index(at + 1));
    }
    let text = text_of(&document);
    assert_eq!(text_of(&stated(records, &order)), text);
    let again = crate::facts::compose(&[&document, &document], &mut unmetered()).unwrap();
    assert_eq!(text_of(&again), text);
    let classes = alike_classes(records);
    let distinct: BTreeSet<usize> = classes.iter().copied().collect();
    assert_eq!(document.dependencies() as usize, distinct.len());
    type Group<'r> = (&'r str, BTreeSet<usize>, BTreeSet<(usize, usize)>);
    let groups: BTreeSet<Group> = records
        .groups
        .iter()
        .map(|(name, direct, replaced)| {
            (
                *name,
                direct.iter().map(|&at| classes[at]).collect(),
                replaced
                    .iter()
                    .map(|&(from, to)| (classes[from], classes[to]))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(document.groups() as usize, groups.len());
    document
}

#[test]
fn nodes_alike_through_cycles_load_as_one() {
    let main = |direct: &[usize]| ("main", direct.to_vec(), Vec::new());
    let cases = [
        (
            Records {
                dependencies: vec![("a", vec![1]), ("a", vec![0])],
                groups: vec![main(&[0])],
                unreached: Vec::new(),
            },
            (1, 1),
        ),
        (
            Records {
                dependencies: vec![("a", vec![0]), ("a", vec![1])],
                groups: vec![main(&[0]), ("test", vec![1], Vec::new())],
                unreached: Vec::new(),
            },
            (1, 2),
        ),
        (
            Records {
                dependencies: vec![("a", vec![0]), ("a", vec![1])],
                groups: vec![main(&[0]), main(&[1])],
                unreached: Vec::new(),
            },
            (1, 1),
        ),
        (
            Records {
                dependencies: vec![
                    ("c", vec![]),
                    ("a", vec![0, 2]),
                    ("b", vec![0, 1]),
                    ("a", vec![0, 4]),
                    ("b", vec![0, 3]),
                ],
                groups: vec![main(&[1]), ("test", vec![3], Vec::new())],
                unreached: Vec::new(),
            },
            (3, 2),
        ),
        (
            Records {
                dependencies: vec![
                    ("a", vec![]),
                    ("a", vec![2]),
                    ("b", vec![3]),
                    ("a", vec![4]),
                    ("b", vec![1]),
                    ("c", vec![0]),
                ],
                groups: vec![("main", vec![5], vec![(0, 1)])],
                unreached: Vec::new(),
            },
            (4, 1),
        ),
    ];
    let mut random = Random(3);
    for (records, (dependencies, groups)) in &cases {
        let document = loads_merging_alike(records, &mut random);
        assert_eq!(document.dependencies(), *dependencies);
        assert_eq!(document.groups(), *groups);
    }
}

#[test]
fn random_cyclic_documents_load_merging_alike_nodes() {
    const PACKAGES: [&str; 2] = ["p0", "p1"];
    for seed in 1..=300 {
        let mut random = Random(seed * 2_654_435_761);
        let packages = 1 + random.index(2);
        let count = 1 + random.index(6);
        let of_package: Vec<usize> = (0..count).map(|_| random.index(packages)).collect();
        let any_of = |random: &mut Random, n: usize| -> Vec<usize> {
            let set: BTreeSet<usize> = (0..n).map(|_| random.index(count)).collect();
            set.into_iter().collect()
        };
        let dependencies = of_package
            .iter()
            .map(|&package| {
                let n = random.index(3);
                (PACKAGES[package], any_of(&mut random, n))
            })
            .collect();
        let groups = (0..1 + random.index(2))
            .map(|at| {
                let (from, to) = (random.index(count), random.index(count));
                let replaced =
                    from != to && of_package[from] == of_package[to] && random.below(2) == 0;
                let n = 1 + random.index(2);
                (
                    ["g0", "g1"][at],
                    any_of(&mut random, n),
                    if replaced {
                        vec![(from, to)]
                    } else {
                        Vec::new()
                    },
                )
            })
            .collect();
        let unreached = if random.below(2) == 0 {
            any_of(&mut random, 1)
        } else {
            Vec::new()
        };
        let records = Records {
            dependencies,
            groups,
            unreached,
        };
        loads_merging_alike(&records, &mut random);
    }
}

#[test]
fn a_long_ring_shares_down_to_its_two_packages() {
    let count = 100_000;
    let records = Records {
        dependencies: (0..count)
            .map(|at| (["a", "b"][at % 2], vec![(at + 1) % count]))
            .collect(),
        groups: vec![("main", vec![0], Vec::new())],
        unreached: Vec::new(),
    };
    let document = stated(&records, &(0..count).collect::<Vec<_>>());
    assert_eq!(document.dependencies(), 2);
    assert_eq!(rows(&document, DEPENDS_ON), [[0, 1], [1, 0]]);
}

#[test]
fn what_no_fact_names_changes_no_bytes() {
    let staged = |unnamed: usize| {
        let mut builder = Builder::new(&mut unmetered());
        for _ in 0..unnamed {
            builder.dependency().unwrap();
            builder.group().unwrap();
            builder.graph();
        }
        let a = package(&mut builder, "a");
        let key = builder.word("m").unwrap();
        let mut graph = builder.graph();
        for _ in 0..unnamed {
            graph.workspace();
        }
        let workspace = graph.workspace();
        for _ in 0..unnamed {
            graph.workspace();
        }
        graph
            .state(MEMBER, &[Term::Workspace(workspace), Term::Word(key)])
            .unwrap();
        graph
            .state(UNREACHED, &[Term::Workspace(workspace), Term::Node(a)])
            .unwrap();
        text_of(&builder.finish(&mut unmetered()).unwrap())
    };
    let text = staged(0);
    assert_eq!(staged(1), text);
    assert_eq!(staged(3), text);
    let mut builder = Builder::new(&mut unmetered());
    let a = package(&mut builder, "a");
    let key = builder.word("m").unwrap();
    let graph = builder.graph().at();
    builder.raw(Some(graph), MEMBER, &[7, key.id()]).unwrap();
    let BNode::Dependency(a) = a else {
        unreachable!("a dependency")
    };
    builder.raw(Some(graph), UNREACHED, &[7, a]).unwrap();
    assert_eq!(text_of(&builder.finish(&mut unmetered()).unwrap()), text);
}

#[test]
fn every_states_what_each_fact_states() {
    let bytes = |document: &Document| {
        let mut text = Vec::new();
        document.write(&mut text, &mut unmetered()).unwrap();
        text
    };
    for seed in 1..300 {
        let (full, every) = (uses_stated(seed, false), uses_stated(seed, true));
        assert_eq!(every.stated, full.stated, "seed {seed}");
        assert_eq!(use_facts(&every.document), every.stated, "seed {seed}");
        assert_eq!(bytes(&every.document), bytes(&full.document), "seed {seed}");
        let covered = |relation: crate::facts::Relation| {
            relation.covered().map_or(0, |cover| cover.tuples.len())
        };
        for (x, y) in every.document.graphs().zip(full.document.graphs()) {
            for ((_, x), (_, y)) in x.relations().zip(y.relations()) {
                assert_eq!(x.len(), y.len(), "seed {seed}");
                assert_eq!(x.stated().len(), y.stated().len(), "seed {seed}");
                assert_eq!(covered(x), covered(y), "seed {seed}");
            }
        }
        let composed = crate::facts::compose(&[&every.document], &mut unmetered()).unwrap();
        assert_eq!(bytes(&composed), bytes(&every.document), "seed {seed}");
        for (x, y) in composed.graphs().zip(every.document.graphs()) {
            for ((_, x), (_, y)) in x.relations().zip(y.relations()) {
                assert_eq!(covered(x), covered(y), "seed {seed}");
                assert_eq!(x.stated().len(), y.stated().len(), "seed {seed}");
            }
        }
    }
}

#[test]
fn every_takes_only_a_covered_column() {
    let mut builder = Builder::new(&mut unmetered());
    let used = builder
        .declare(
            "test.use",
            &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
            None,
            &[],
        )
        .unwrap();
    let group = builder.group().unwrap();
    let key = builder.word("k").unwrap();
    assert!(
        builder
            .define(NAME, &[Term::Node(group), Term::Every])
            .is_err()
    );
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    let at = |column: usize| {
        let mut terms = vec![
            Term::Workspace(workspace),
            Term::Word(key),
            Term::Node(group),
            Term::Every,
        ];
        terms.swap(column, 3);
        terms
    };
    for column in 0..3 {
        assert!(graph.state(used, &at(column)).is_err(), "column {column}");
    }
    graph.state(used, &at(3)).unwrap();
    assert!(builder.finish(&mut unmetered()).unwrap().graphs().len() == 0);
}

#[test]
fn every_counts_in_the_order_of_workspaces() {
    let build = |every: bool, values: [&str; 2]| {
        let mut builder = Builder::new(&mut unmetered());
        let nodes = [package(&mut builder, "a"), package(&mut builder, "b")];
        edge(&mut builder, nodes[0], nodes[1]);
        let group = builder.group().unwrap();
        let name = builder.word("g").unwrap();
        builder
            .define(NAME, &[Term::Node(group), Term::Word(name)])
            .unwrap();
        builder
            .define(DIRECT, &[Term::Node(group), Term::Node(nodes[0])])
            .unwrap();
        let used = builder
            .declare(
                "test.use",
                &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
                Some(&json!({"type": "string"})),
                &[],
            )
            .unwrap();
        let key = builder.word("k").unwrap();
        let mut graph = builder.graph();
        for value in values {
            let workspace = graph.workspace();
            let at = || {
                [
                    Term::Workspace(workspace),
                    Term::Word(key),
                    Term::Node(group),
                ]
            };
            graph.state(GROUP, &at()).unwrap();
            let value = json!(value);
            if every {
                graph
                    .state(
                        used,
                        &[
                            Term::Workspace(workspace),
                            Term::Word(key),
                            Term::Node(group),
                            Term::Every,
                            Term::Value(&value),
                        ],
                    )
                    .unwrap();
            } else {
                for node in nodes {
                    graph
                        .state(
                            used,
                            &[
                                Term::Workspace(workspace),
                                Term::Word(key),
                                Term::Node(group),
                                Term::Node(node),
                                Term::Value(&value),
                            ],
                        )
                        .unwrap();
                }
            }
        }
        let mut text = Vec::new();
        builder
            .finish(&mut unmetered())
            .unwrap()
            .write(&mut text, &mut unmetered())
            .unwrap();
        text
    };
    for values in [["x", "y"], ["y", "x"]] {
        assert_eq!(build(true, values), build(false, values));
        assert_eq!(build(true, values), build(true, ["x", "y"]));
    }
}

#[test]
fn a_workspace_only_covered_facts_name_is_numbered() {
    let mut builder = Builder::new(&mut unmetered());
    let used = builder
        .declare(
            "test.use",
            &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
            None,
            &[],
        )
        .unwrap();
    let a = package(&mut builder, "a");
    let group = builder.group().unwrap();
    let name = builder.word("main").unwrap();
    builder
        .define(NAME, &[Term::Node(group), Term::Word(name)])
        .unwrap();
    builder
        .define(DIRECT, &[Term::Node(group), Term::Node(a)])
        .unwrap();
    let key = builder.word("k").unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(
            used,
            &[
                Term::Workspace(workspace),
                Term::Word(key),
                Term::Node(group),
                Term::Every,
            ],
        )
        .unwrap();
    let document = builder.finish(&mut unmetered()).unwrap();
    assert_eq!(document.graph(0).workspaces(), 1);
    assert!(
        String::from_utf8(text_of(&document))
            .unwrap()
            .contains("test.use")
    );
}

fn noted(notes: bool) -> Document {
    let mut builder = Builder::new(&mut unmetered());
    package(&mut builder, "alpha");
    let note = builder
        .declare("test.note", &[Sort::Workspace, Sort::Word], None, &[])
        .unwrap();
    let keys = ["b", "a", "c"].map(|key| builder.word(key).unwrap());
    let only = builder.word("only-a-note").unwrap();
    let mut graph = builder.graph();
    for (at, &key) in keys.iter().enumerate() {
        let workspace = graph.workspace();
        graph
            .state(MEMBER, &[Term::Workspace(workspace), Term::Word(keys[0])])
            .unwrap();
        if notes {
            let noted = if at == 0 { only } else { key };
            graph
                .state(note, &[Term::Workspace(workspace), Term::Word(noted)])
                .unwrap();
        }
    }
    builder.finish(&mut unmetered()).unwrap()
}

#[test]
fn a_document_writes_without_a_predicate_as_one_never_stating_it() {
    let note = noted(true)
        .predicates()
        .iter()
        .position(|predicate| &*predicate.name == "test.note")
        .unwrap() as u32;
    let mut text = Vec::new();
    noted(true)
        .write_without(&[note], &mut text, &mut unmetered())
        .unwrap();
    assert_eq!(text, text_of(&noted(false)));
    let mut unchanged = Vec::new();
    noted(false)
        .write_without(&[note], &mut unchanged, &mut unmetered())
        .unwrap();
    assert_eq!(unchanged, text_of(&noted(false)));
    assert!(
        noted(true)
            .write_without(&[PACKAGE], &mut Vec::new(), &mut unmetered())
            .is_err()
    );
}

/// A graph whose one workspace has member `k` in group `g`, which depends
/// directly on `a`; `nodes` packages beside it, `replaced` pairs of them in `g`.
fn merging(
    nodes: &[&str],
    replaced: &[(usize, usize)],
    state: impl Fn(&mut Builder, &[BNode], u32),
) -> Vec<u8> {
    let mut builder = Builder::new(&mut unmetered());
    let a = package(&mut builder, "a");
    let nodes: Vec<BNode> = nodes
        .iter()
        .map(|name| package(&mut builder, name))
        .collect();
    let group = builder.group().unwrap();
    let name = builder.word("g").unwrap();
    builder
        .define(NAME, &[Term::Node(group), Term::Word(name)])
        .unwrap();
    builder
        .define(DIRECT, &[Term::Node(group), Term::Node(a)])
        .unwrap();
    for &(from, to) in replaced {
        builder
            .define(
                REPLACED,
                &[
                    Term::Node(group),
                    Term::Node(nodes[from]),
                    Term::Node(nodes[to]),
                ],
            )
            .unwrap();
    }
    let at = builder
        .declare(
            "test.at",
            &[Sort::Workspace, Sort::Word, Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let key = builder.word("k").unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(
            GROUP,
            &[
                Term::Workspace(workspace),
                Term::Word(key),
                Term::Node(group),
            ],
        )
        .unwrap();
    state(&mut builder, &nodes, at);
    text_of(&builder.finish(&mut unmetered()).unwrap())
}

fn at(builder: &mut Builder, predicate: u32, key: Option<&str>, node: BNode, value: &str) {
    let key = key.map(|key| builder.word(key).unwrap());
    let value = json!(value);
    builder
        .graph_at(0)
        .state(
            predicate,
            &[
                Term::Workspace(0),
                key.map_or(Term::Every, Term::Word),
                Term::Node(node),
                Term::Value(&value),
            ],
        )
        .unwrap();
}

#[test]
fn a_covered_member_fact_reaches_a_twin_of_what_a_group_reaches() {
    let covered = merging(&["a"], &[], |builder, nodes, predicate| {
        at(builder, predicate, None, nodes[0], "020")
    });
    let plain = merging(&["a"], &[], |builder, nodes, predicate| {
        at(builder, predicate, Some("k"), nodes[0], "020")
    });
    assert_eq!(covered, plain);
    assert!(String::from_utf8(covered).unwrap().contains("020"));
}

#[test]
fn a_covered_member_fact_follows_a_replacement_of_a_twin() {
    let replaced = &[(0, 1)];
    let gone = merging(&["a", "b"], replaced, |builder, nodes, predicate| {
        at(builder, predicate, None, nodes[0], "never")
    });
    let none = merging(&["a", "b"], replaced, |_, _, _| {});
    assert_eq!(gone, none);
    let covered = merging(&["a", "b"], replaced, |builder, nodes, predicate| {
        at(builder, predicate, None, nodes[1], "b's")
    });
    let plain = merging(&["a", "b"], replaced, |builder, nodes, predicate| {
        at(builder, predicate, Some("k"), nodes[1], "b's")
    });
    assert_eq!(covered, plain);
}

/// Facts `(g, d, workspace or word, w)` of a group reaching `a` and `b`, the
/// workspaces made in `order`, covered or each stated.
fn union_named(order: [usize; 2], every: bool, alone: bool) -> Vec<u8> {
    let mut builder = Builder::new(&mut unmetered());
    let nodes = [package(&mut builder, "a"), package(&mut builder, "b")];
    edge(&mut builder, nodes[0], nodes[1]);
    let group = builder.group().unwrap();
    builder
        .define(DIRECT, &[Term::Node(group), Term::Node(nodes[0])])
        .unwrap();
    let union = crate::facts::Union::of(&[Sort::Word, Sort::Workspace]).unwrap();
    let used = builder
        .declare(
            "test.in",
            &[
                Sort::Group,
                Sort::Dependency,
                Sort::Union(union),
                Sort::Word,
            ],
            None,
            &[],
        )
        .unwrap();
    let words = ["x", "y"].map(|text| builder.word(text).unwrap());
    let key = builder.word("k").unwrap();
    let mut graph = builder.graph();
    let workspaces = [graph.workspace(), graph.workspace()];
    if !alone {
        for &workspace in &workspaces {
            graph
                .state(MEMBER, &[Term::Workspace(workspace), Term::Word(key)])
                .unwrap();
        }
    }
    for at in order {
        let named = [
            Term::Node(group),
            Term::Every,
            Term::Workspace(workspaces[at]),
            Term::Word(words[at]),
        ];
        if every {
            graph.state(used, &named).unwrap();
        } else {
            for node in nodes {
                let mut terms = named;
                terms[1] = Term::Node(node);
                graph.state(used, &terms).unwrap();
            }
        }
    }
    text_of(&builder.finish(&mut unmetered()).unwrap())
}

#[test]
fn covered_facts_naming_a_workspace_through_a_union_order_it() {
    for alone in [true, false] {
        for order in [[0, 1], [1, 0]] {
            assert_eq!(
                union_named(order, true, alone),
                union_named(order, false, alone)
            );
            assert_eq!(
                union_named(order, true, alone),
                union_named([0, 1], true, alone)
            );
        }
    }
}

#[test]
fn covered_facts_past_what_a_pool_counts_are_refused() {
    let mut builder = Builder::new(&mut unmetered());
    let group = builder.group().unwrap();
    for at in 0..=u16::MAX as u32 + 1 {
        let node = package(&mut builder, &format!("p{at}"));
        builder
            .define(DIRECT, &[Term::Node(group), Term::Node(node)])
            .unwrap();
    }
    let used = builder
        .declare(
            "test.tag",
            &[Sort::Group, Sort::Dependency, Sort::Word],
            None,
            &[],
        )
        .unwrap();
    let words: Vec<_> = (0..=u16::MAX as u32 + 1)
        .map(|at| builder.word(&format!("t{at}")).unwrap())
        .collect();
    let mut graph = builder.graph();
    for word in words {
        graph
            .state(used, &[Term::Node(group), Term::Every, Term::Word(word)])
            .unwrap();
    }
    let Err(fail) = builder.finish(&mut unmetered()) else {
        panic!("a count past 2^32 is refused");
    };
    assert!(format!("{fail:?}").contains("test.tag"), "{fail:?}");
}

#[test]
fn a_workspace_only_a_covered_union_column_names_is_numbered() {
    let mut builder = Builder::new(&mut unmetered());
    let a = package(&mut builder, "a");
    let group = builder.group().unwrap();
    builder
        .define(DIRECT, &[Term::Node(group), Term::Node(a)])
        .unwrap();
    let union = crate::facts::Union::of(&[Sort::Word, Sort::Workspace]).unwrap();
    let used = builder
        .declare(
            "test.in",
            &[
                Sort::Group,
                Sort::Dependency,
                Sort::Union(union),
                Sort::Word,
            ],
            None,
            &[],
        )
        .unwrap();
    let [x, w] = ["x", "w"].map(|text| builder.word(text).unwrap());
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(
            used,
            &[
                Term::Node(group),
                Term::Node(a),
                Term::Word(x),
                Term::Word(w),
            ],
        )
        .unwrap();
    graph
        .state(
            used,
            &[
                Term::Node(group),
                Term::Every,
                Term::Workspace(workspace),
                Term::Word(w),
            ],
        )
        .unwrap();
    let document = builder.finish(&mut unmetered()).unwrap();
    assert_eq!(document.graph(0).workspaces(), 1);
}

#[test]
fn equal_graphs_are_one_however_their_facts_are_stated() {
    type Fact<'a> = (Option<&'a str>, usize, &'a str);
    let build = |length: usize, graphs: &[&[Fact]]| {
        let mut builder = Builder::new(&mut unmetered());
        let chain: Vec<BNode> = (0..length)
            .map(|at| package(&mut builder, &format!("p{at}")))
            .collect();
        chain
            .windows(2)
            .for_each(|pair| edge(&mut builder, pair[0], pair[1]));
        let group = builder.group().unwrap();
        let name = builder.word("g").unwrap();
        builder
            .define(NAME, &[Term::Node(group), Term::Word(name)])
            .unwrap();
        builder
            .define(DIRECT, &[Term::Node(group), Term::Node(chain[0])])
            .unwrap();
        let at = builder
            .declare(
                "test.at",
                &[Sort::Workspace, Sort::Word, Sort::Dependency],
                Some(&json!({"type": "string"})),
                &[],
            )
            .unwrap();
        let on = builder
            .declare(
                "test.on",
                &[Sort::Workspace, Sort::Word, Sort::Dependency],
                None,
                &[],
            )
            .unwrap();
        let keys = [builder.word("k1").unwrap(), builder.word("k2").unwrap()];
        for &facts in graphs {
            let mut graph = builder.graph();
            let workspace = graph.workspace();
            for key in keys {
                graph
                    .state(
                        GROUP,
                        &[
                            Term::Workspace(workspace),
                            Term::Word(key),
                            Term::Node(group),
                        ],
                    )
                    .unwrap();
            }
            for key in keys {
                graph
                    .state(
                        on,
                        &[
                            Term::Workspace(workspace),
                            Term::Word(key),
                            Term::Node(chain[1]),
                        ],
                    )
                    .unwrap();
            }
            for &(key, dependency, value) in facts {
                let key = match key {
                    Some("k1") => Term::Word(keys[0]),
                    Some(_) => Term::Word(keys[1]),
                    None => Term::Every,
                };
                graph
                    .state(
                        at,
                        &[
                            Term::Workspace(workspace),
                            key,
                            Term::Node(chain[dependency]),
                            Term::Value(&json!(value)),
                        ],
                    )
                    .unwrap();
            }
        }
        builder.finish(&mut unmetered()).unwrap()
    };
    let bytes = |document: &Document| {
        let mut text = Vec::new();
        document.write(&mut text, &mut unmetered()).unwrap();
        text
    };
    for length in [2, 10] {
        let last = length - 1;
        let every: &[Fact] = &[(None, last, "x")];
        let each: &[Fact] = &[(Some("k1"), last, "x"), (Some("k2"), last, "x")];
        let document = build(length, &[every, each]);
        assert_eq!(document.graphs().len(), 1, "length {length}");
        assert_eq!(bytes(&document), bytes(&build(length, &[each])));
        let read = Document::read(&bytes(&document), &mut unmetered()).unwrap();
        assert_eq!(bytes(&read), bytes(&document));
        let composed = crate::facts::compose(&[&document], &mut unmetered()).unwrap();
        assert_eq!(bytes(&composed), bytes(&document));
        let apart = build(
            length,
            &[
                &[(None, last, "x"), (Some("k1"), 0, "y")],
                &[(None, last, "x"), (Some("k2"), 0, "y")],
            ],
        );
        assert_eq!(apart.graphs().len(), 2, "length {length}");
    }
}

#[test]
fn noncharacters_are_refused_before_they_are_written() {
    let mut builder = Builder::new(&mut unmetered());
    assert!(builder.word("pkg:x\u{FDD0}").is_err());
    assert!(builder.word("pkg:x\u{FFFF}").is_err());
    assert!(
        builder
            .declare("test.n\u{FFFF}", &[Sort::Word], None, &[])
            .is_err()
    );
    assert!(
        builder
            .declare(
                "test.e",
                &[Sort::Word],
                Some(&json!({"type": "enum", "values": ["a\u{FDD0}"]})),
                &[],
            )
            .is_err()
    );
    for value in [
        json!("x\u{FFFE}y"),
        json!({"a\u{FFFF}": 1}),
        json!([{"tags": ["\u{1FFFE}"]}]),
    ] {
        let mut builder = Builder::new(&mut unmetered());
        let note = builder
            .declare(
                "test.note",
                &[Sort::Word],
                Some(&json!({"type": "json"})),
                &[],
            )
            .unwrap();
        let word = builder.word("a").unwrap();
        builder
            .graph()
            .state(note, &[Term::Word(word), Term::Value(&value)])
            .unwrap();
        assert!(builder.finish(&mut unmetered()).is_err(), "{value}");
    }
}

#[test]
fn a_workspace_no_fact_names_changes_no_bytes() {
    let build = |unnamed: bool| {
        let mut builder = Builder::new(&mut unmetered());
        let a = package(&mut builder, "a");
        let b = package(&mut builder, "b");
        edge(&mut builder, a, b);
        let group = builder.group().unwrap();
        builder
            .define(DIRECT, &[Term::Node(group), Term::Node(a)])
            .unwrap();
        let used = builder
            .declare(
                "test.use",
                &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
                Some(&json!({"type": "string"})),
                &[],
            )
            .unwrap();
        let key = builder.word("k").unwrap();
        let mut graph = builder.graph();
        if unnamed {
            graph.workspace();
        }
        let workspace = graph.workspace();
        let at = [
            Term::Workspace(workspace),
            Term::Word(key),
            Term::Node(group),
        ];
        graph.state(GROUP, &at).unwrap();
        let value = json!("x");
        graph
            .state(
                used,
                &[at[0], at[1], at[2], Term::Every, Term::Value(&value)],
            )
            .unwrap();
        let mut text = Vec::new();
        builder
            .finish(&mut unmetered())
            .unwrap()
            .write(&mut text, &mut unmetered())
            .unwrap();
        text
    };
    assert_eq!(build(true), build(false));
}

#[test]
fn a_covered_fact_standing_for_none_names_no_workspace() {
    let build = |empty: bool| {
        let mut builder = Builder::new(&mut unmetered());
        let a = package(&mut builder, "a");
        let group = builder.group().unwrap();
        builder
            .define(DIRECT, &[Term::Node(group), Term::Node(a)])
            .unwrap();
        let at = builder
            .declare(
                "test.at",
                &[Sort::Workspace, Sort::Word, Sort::Dependency],
                None,
                &[],
            )
            .unwrap();
        let key = builder.word("k").unwrap();
        let mut graph = builder.graph();
        let named = graph.workspace();
        graph
            .state(
                GROUP,
                &[Term::Workspace(named), Term::Word(key), Term::Node(group)],
            )
            .unwrap();
        graph
            .state(at, &[Term::Workspace(named), Term::Every, Term::Node(a)])
            .unwrap();
        if empty {
            let other = graph.workspace();
            graph
                .state(at, &[Term::Workspace(other), Term::Every, Term::Node(a)])
                .unwrap();
        }
        let mut text = Vec::new();
        builder
            .finish(&mut unmetered())
            .unwrap()
            .write(&mut text, &mut unmetered())
            .unwrap();
        text
    };
    assert_eq!(build(true), build(false));
}
