use serde_json::json;

use crate::facts::predicates::{
    DEPENDS_ON, DIRECT, GROUP, MEMBER, NAME, PACKAGE, ROOT, UNRESOLVED, WRITTEN_AT,
};
use crate::facts::{BNode, Builder, Document, Sort, Term, Value};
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
    let relation = document.define(predicate);
    (0..relation.len())
        .map(|at| relation.tuple(at).collect())
        .collect()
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
    assert_eq!(rows(&document, UNRESOLVED), [[1]]);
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
    let graph = &document.graphs()[0];
    assert_eq!(graph.workspaces(), 3);
    let members = graph.relation(MEMBER).unwrap();
    assert_eq!(members.len(), 1);
    let roots = graph.relation(ROOT).unwrap();
    assert_eq!(roots.column(1), [0, 1]);
    assert_eq!(members.column(0)[0], roots.column(0)[0]);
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
    let relation = document.graphs()[0].relation(note).unwrap();
    let texts: Vec<String> = relation
        .column(1)
        .iter()
        .map(|&value| document.values().canonical(value))
        .collect();
    assert_eq!(texts, ["2", r#"{"a":[1.5,"x"],"b":18446744073709551615}"#]);
    let Value::Object(object) = document.values().get(relation.column(1)[1]) else {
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
    let value = first.graphs()[0].relation(note).unwrap().column(1)[0];

    let mut builder = Builder::new(&mut unmetered());
    let again = builder.declare_from(&first, note).unwrap();
    assert_eq!(builder.declare_from(&first, ROOT).unwrap(), ROOT);
    let word = builder.word("w").unwrap();
    builder
        .graph()
        .state(again, &[Term::Word(word), Term::Stored(&first, value)])
        .unwrap();
    let second = builder.finish(&mut unmetered()).unwrap();
    let copied = second.graphs()[0].relation(again).unwrap().column(1)[0];
    assert_eq!(second.values().canonical(copied), r#"["x","y"]"#);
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
    assert_eq!(numbering.graphs, [0]);
    assert_eq!(numbering.workspaces, [vec![1, 0]]);
    assert_eq!(numbering.nodes, [Some(1), Some(0), Some(2)]);
    assert_eq!(document.dependencies(), 2);
    let _ = (a, b);
}

fn shape(document: &Document) -> String {
    let mut graphs: Vec<String> = document
        .graphs()
        .iter()
        .map(|graph| {
            let relations: Vec<String> = graph
                .relations()
                .map(|(predicate, relation)| {
                    let tuples: Vec<Vec<u32>> = (0..relation.len())
                        .map(|at| relation.tuple(at).collect())
                        .collect();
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
        names[crate::facts::predicates::PRODUCER as usize],
        "producer"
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
