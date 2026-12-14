use std::io::{Cursor, Read, Seek, SeekFrom};

use serde_json::json;

use crate::facts::predicates::{
    DECLARED_AT, DEFINED_AT, DEPENDS_ON, DIRECT, ENVIRONMENT, GENERATED_BY, GROUP, INCOMPLETE,
    MEMBER, MEMBER_PACKAGE, MODULE, NAME, PACKAGE, REPLACED, ROOT, SOURCE, TOOL, UNREACHED,
    UNRESOLVED, WRITTEN_AT,
};
use crate::facts::value::{EXACT, Values};
use crate::facts::{BNode, Builder, Document, Sort, Term, Union};
use crate::testing::Random;
use crate::work::{Done, unmetered};

fn macrograph(document: &Document) -> String {
    let mut out = Vec::new();
    super::write(document, &mut out, &mut unmetered()).unwrap();
    String::from_utf8(out).unwrap()
}

fn micrograph(document: &Document) -> String {
    let mut out = Vec::new();
    document.write(&mut out, &mut unmetered()).unwrap();
    String::from_utf8(out).unwrap()
}

/// Hands out a few bytes a read, so text is checked across piece boundaries.
struct Pieces(Cursor<Vec<u8>>);

impl Read for Pieces {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let most = into.len().min(7);
        self.0.read(&mut into[..most])
    }
}

impl Seek for Pieces {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

/// `read`, checked against `read_from` on the text after a prefix it must not read.
fn read(text: &str) -> Done<Document> {
    let whole = super::read(text.as_bytes(), &mut unmetered());
    let mut input = Pieces(Cursor::new(format!("no json{text}").into_bytes()));
    input.seek(SeekFrom::Start(7)).unwrap();
    let streamed = super::read_from(input, &mut unmetered());
    match (&whole, &streamed) {
        (Ok(whole), Ok(streamed)) => {
            assert_eq!(micrograph(whole), micrograph(streamed));
            let at = |document: &Document| -> Vec<Box<str>> {
                document
                    .skipped()
                    .iter()
                    .map(|skip| skip.at.clone())
                    .collect()
            };
            assert_eq!(at(whole), at(streamed));
        }
        (Err(whole), Err(streamed)) => {
            let unplaced = |fail: &crate::work::Fail| {
                let message = format!("{fail:?}");
                message
                    .split(" at line ")
                    .next()
                    .unwrap_or_default()
                    .to_string()
            };
            assert_eq!(unplaced(whole), unplaced(streamed));
        }
        (whole, streamed) => panic!(
            "{:?} read whole, {:?} read in pieces",
            whole.as_ref().err(),
            streamed.as_ref().err()
        ),
    }
    whole
}

fn round_trips(document: &Document) -> String {
    let text = macrograph(document);
    let again = read(&text).unwrap_or_else(|fail| panic!("{fail:?} reading\n{text}"));
    assert_eq!(micrograph(&again), micrograph(document), "{text}");
    assert_eq!(macrograph(&again), text);
    text
}

fn package(builder: &mut Builder, name: &str) -> BNode {
    let node = builder.dependency().unwrap();
    let word = builder.word(name).unwrap();
    builder
        .define(PACKAGE, &[Term::Node(node), Term::Word(word)])
        .unwrap();
    node
}

fn define(builder: &mut Builder, predicate: u32, nodes: &[BNode]) {
    let terms: Vec<Term> = nodes.iter().map(|&node| Term::Node(node)).collect();
    builder.define(predicate, &terms).unwrap();
}

fn named(builder: &mut Builder, group: BNode, name: &str) {
    let word = builder.word(name).unwrap();
    builder
        .define(NAME, &[Term::Node(group), Term::Word(word)])
        .unwrap();
}

fn spec_example() -> Document {
    let mut builder = Builder::new(&mut unmetered());
    let maven = "pkg:maven/com.google";
    let access_1 = package(
        &mut builder,
        &format!("{maven}.guava/failureaccess@1.0.1?type=jar"),
    );
    let access_2 = package(
        &mut builder,
        &format!("{maven}.guava/failureaccess@1.0.2?type=jar"),
    );
    let guava_1 = package(
        &mut builder,
        &format!("{maven}.guava/guava@33.0.0-jre?type=jar"),
    );
    let guava_2 = package(
        &mut builder,
        &format!("{maven}.guava/guava@33.0.0-jre?type=jar"),
    );
    let jimfs = package(&mut builder, &format!("{maven}.jimfs/jimfs@1.3.0?type=jar"));
    let module = builder.dependency().unwrap();
    let a = builder.word("org.example:a").unwrap();
    builder
        .define(MODULE, &[Term::Node(module), Term::Word(a)])
        .unwrap();
    define(&mut builder, DEPENDS_ON, &[guava_1, access_1]);
    define(&mut builder, DEPENDS_ON, &[guava_2, access_2]);
    define(&mut builder, DEPENDS_ON, &[jimfs, guava_2]);
    define(&mut builder, DEPENDS_ON, &[module, guava_2]);
    let a_main = builder.group().unwrap();
    named(&mut builder, a_main, "main");
    define(&mut builder, DIRECT, &[a_main, guava_2]);
    let b_main = builder.group().unwrap();
    named(&mut builder, b_main, "main");
    define(&mut builder, DIRECT, &[b_main, jimfs]);
    define(&mut builder, DIRECT, &[b_main, module]);
    define(&mut builder, REPLACED, &[b_main, guava_2, guava_1]);
    let a_test = builder.group().unwrap();
    named(&mut builder, a_test, "test");
    define(&mut builder, DIRECT, &[a_test, guava_2]);
    let words: Vec<_> = [
        "maven",
        "pom.xml",
        "org.example:parent",
        "org.example:b",
        "pkg:maven/org.example/a@1.0",
    ]
    .iter()
    .map(|word| builder.word(word).unwrap())
    .collect();
    let [maven, pom, parent, b, a_package] = words[..] else {
        unreachable!()
    };
    let mut graph = builder.graph();
    let w = Term::Workspace(graph.workspace());
    let state = |graph: &mut crate::facts::GraphBuilder, predicate, terms: &[Term]| {
        graph.state(predicate, terms).unwrap()
    };
    state(&mut graph, TOOL, &[Term::Word(maven)]);
    state(&mut graph, SOURCE, &[Term::Word(pom)]);
    let generated_by = json!({"name": "example-tool", "version": "1.0.0"});
    state(&mut graph, GENERATED_BY, &[Term::Value(&generated_by)]);
    let w = || match w {
        Term::Workspace(at) => Term::Workspace(at),
        _ => unreachable!(),
    };
    state(&mut graph, ROOT, &[w(), Term::Word(parent)]);
    for key in [a, b, parent] {
        state(&mut graph, MEMBER, &[w(), Term::Word(key)]);
    }
    state(
        &mut graph,
        MEMBER_PACKAGE,
        &[w(), Term::Word(a), Term::Word(a_package)],
    );
    state(&mut graph, GROUP, &[w(), Term::Word(a), Term::Node(a_main)]);
    state(&mut graph, GROUP, &[w(), Term::Word(a), Term::Node(a_test)]);
    state(&mut graph, GROUP, &[w(), Term::Word(b), Term::Node(b_main)]);
    let environment = json!({"java": "21.0.3", "maven": "3.9.9"});
    state(&mut graph, ENVIRONMENT, &[w(), Term::Value(&environment)]);
    for (key, file) in [(a, "a/pom.xml"), (b, "b/pom.xml"), (parent, "pom.xml")] {
        let location = json!({ "file": file });
        state(
            &mut graph,
            DEFINED_AT,
            &[w(), Term::Word(key), Term::Value(&location)],
        );
    }
    let declared = json!({"file": "a/pom.xml", "start": 812, "end": 961});
    state(
        &mut graph,
        DECLARED_AT,
        &[
            w(),
            Term::Word(a),
            Term::Node(guava_2),
            Term::Value(&declared),
        ],
    );
    builder.finish(&mut unmetered()).unwrap()
}

const SPEC_EXAMPLE: &str = r#"{
  "spec": "micro-sbom",
  "encoding": "macrograph",
  "version": 1,
  "dependencies": [
    { "module": ["org.example:a"], "dependsOn": [4] },
    { "package": ["pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar"] },
    { "package": ["pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar"] },
    {
      "package": ["pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"],
      "dependsOn": [1]
    },
    {
      "package": ["pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"],
      "dependsOn": [2]
    },
    {
      "package": ["pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar"],
      "dependsOn": [4]
    }
  ],
  "groups": [
    { "name": ["main"], "direct": [0, 5], "replaced": [[4, 3]] },
    { "name": ["main"], "direct": [4] },
    { "name": ["test"], "direct": [4] }
  ],
  "graphs": [
    {
      "tool": ["maven"],
      "source": ["pom.xml"],
      "generatedBy": [{ "name": "example-tool", "version": "1.0.0" }],
      "workspaces": [
        {
          "environment": [{ "java": "21.0.3", "maven": "3.9.9" }],
          "members": {
            "org.example:a": {
              "member": true,
              "memberPackage": ["pkg:maven/org.example/a@1.0"],
              "group": [1, 2],
              "definedAt": [{ "file": "a/pom.xml" }],
              "declaredAt": [
                [4, { "end": 961, "file": "a/pom.xml", "start": 812 }]
              ]
            },
            "org.example:b": {
              "member": true,
              "group": [0],
              "definedAt": [{ "file": "b/pom.xml" }]
            },
            "org.example:parent": {
              "member": true,
              "root": true,
              "definedAt": [{ "file": "pom.xml" }]
            }
          }
        }
      ]
    }
  ]
}
"#;

#[test]
fn the_spec_example_is_canonical() {
    let document = spec_example();
    assert_eq!(round_trips(&document), SPEC_EXAMPLE);
}

#[test]
fn layout_order_and_repeats_state_nothing() {
    let document = spec_example();
    let shuffled = r#"{"graphs":[{"workspaces":[{"members":{
        "org.example:parent":{"definedAt":[{"file":"pom.xml"}],"root":true,"member":true},
        "org.example:b":{"definedAt":[{"file":"b/pom.xml"}],"group":[0],"member":true},
        "org.example:a":{"group":[2,1,2],"member":true,"memberPackage":["pkg:maven/org.example/a@1.0"],
          "definedAt":[{"file":"a/pom.xml"}],"declaredAt":[[4,{"start":812,"file":"a/pom.xml","end":961}]]}},
        "environment":[{"maven":"3.9.9","java":"21.0.3"}]}],
      "generatedBy":[{"version":"1.0.0","name":"example-tool"}],"source":["pom.xml"],"tool":["maven","maven"]}],
      "groups":[{"direct":[1,0],"replaced":[[4,3]],"name":["main"]},{"name":["test"],"direct":[5]},{"name":["main"],"direct":[4]}],
      "dependencies":[{"dependsOn":[4],"module":["org.example:a"]},{"package":["pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar"],"dependsOn":[4]},
        {"package":["pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar"]},
        {"dependsOn":[2],"package":["pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"]},
        {"package":["pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"],"dependsOn":[6]},
        {"package":["pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"],"dependsOn":[6]},
        {"package":["pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar"]}],
      "version":1,"encoding":"macrograph","spec":"micro-sbom"}"#;
    assert_eq!(micrograph(&read(shuffled).unwrap()), micrograph(&document));
}

#[test]
fn a_workspace_no_fact_names_states_nothing() {
    let text = SPEC_EXAMPLE.replacen("\"workspaces\": [", "\"workspaces\": [{},", 1);
    assert_eq!(
        micrograph(&read(&text).unwrap()),
        micrograph(&spec_example())
    );
}

#[test]
fn wrong_shapes_are_no_text_errors() {
    let text = SPEC_EXAMPLE.replacen("\"groups\": [", "\"groups\": 3, \"g\": [", 1);
    assert!(matches!(read(&text), Err(crate::work::Fail::Error(_))));
}

#[test]
fn readers_skip_what_they_do_not_know() {
    let text = SPEC_EXAMPLE
        .replacen("\"version\": 1,", "\"version\": 1, \"later\": 2,", 1)
        .replace("\"dependsOn\": [", "\"later\": 0, \"dependsOn\": [")
        .replacen("\"member\": true,", "\"member\": true, \"later\": [1],", 1);
    let document = read(&text).unwrap();
    assert_eq!(micrograph(&document), micrograph(&spec_example()));
    let skipped: Vec<&str> = document.skipped().iter().map(|skip| &*skip.at).collect();
    assert_eq!(
        skipped,
        [
            "later",
            "dependencies.*.later",
            "graphs.0.workspaces.*.members.*.later"
        ]
    );
}

#[test]
fn malformed_macrographs_are_refused() {
    for (from, to, problem) in [
        (
            "\"dependsOn\": [1]",
            "\"dependsOn\": [6]",
            "names dependency 6 of 6",
        ),
        ("\"group\": [0]", "\"group\": [3]", "names group 3 of 3"),
        ("\"root\": true", "\"root\": false", "takes true"),
        (
            "\"member\": true,\n              \"memberPackage\"",
            "\"member\": [],\n              \"memberPackage\"",
            "takes true",
        ),
        ("\"group\": [0]", "\"group\": []", "lists no fact"),
        ("[4, { \"end\"", "[4, 1, { \"end\"", "too many terms"),
        (
            "\"tool\": [\"maven\"]",
            "\"package\": [\"maven\"]",
            "graphs.0.package: is not stated here",
        ),
        (
            "{ \"file\": \"pom.xml\" }",
            "{ \"file\": 7 }",
            "does not take",
        ),
        ("\"version\": 1", "\"version\": 2", "version is not 1"),
        ("\"micro-sbom\"", "\"micro\"", "spec is not micro-sbom"),
        (
            "\"macrograph\"",
            "\"micrograph\"",
            "encoding is not macrograph",
        ),
        ("\"graphs\"", "\"graphz\"", "has graphs"),
        (
            "[4, { \"end\": 961, \"file\": \"a/pom.xml\", \"start\": 812 }]",
            "[4]",
            "short of terms",
        ),
        ("\"group\": [0]", "\"group\": [2147483648]", "past 2^31"),
    ] {
        let text = SPEC_EXAMPLE.replacen(from, to, 1);
        assert_ne!(text, SPEC_EXAMPLE, "{from}");
        let refused = read(&text).err().unwrap_or_else(|| panic!("{to} is read"));
        let message = format!("{refused:?}");
        assert!(message.contains(problem), "{message} for {to}");
    }
    let doubled = SPEC_EXAMPLE.replacen(
        "\"tool\": [\"maven\"],",
        "\"tool\": [\"maven\"], \"tool\": [],",
        1,
    );
    assert!(matches!(read(&doubled), Err(crate::work::Fail::Text(_))));
    for (term, problem) in [
        ("{}", "names no term"),
        ("{ \"file\": 0 }", "names a term of sort file"),
        ("{ \"word\": \"a\" }", "names a term of sort word"),
        (
            "{ \"dependency\": 0, \"group\": 0 }",
            "names two terms in one",
        ),
        ("{ \"dependency\": 2147483648 }", "names a node past 2^31"),
    ] {
        let text = format!(
            r#"{{ "spec": "micro-sbom", "encoding": "macrograph", "version": 1,
              "declarations": [{{ "name": "at", "columns": [["dependency", "group"]] }}],
              "dependencies": [{{ "package": ["p"] }}],
              "graphs": [{{ "at": [{term}] }}] }}"#
        );
        let message = format!("{:?}", read(&text).err().expect("refused"));
        assert!(message.contains(problem), "{message} for {term}");
    }
}

#[test]
fn a_union_term_names_the_workspace_its_position_lists() {
    let text = r#"{ "spec": "micro-sbom", "encoding": "macrograph", "version": 1,
      "declarations": [{ "name": "at", "columns": [["word", "workspace"]] }],
      "graphs": [{ "at": [{ "workspace": 1 }],
        "workspaces": [{}, { "members": { "a": { "member": true } } }] }] }"#;
    let again = round_trips(&read(text).unwrap());
    assert!(again.contains("\"at\": [{ \"workspace\": 0 }]"), "{again}");
    assert_eq!(again.matches("\"members\"").count(), 1, "{again}");
}

#[test]
fn integers_past_64_bits_read_exactly() {
    let mut builder = Builder::new(&mut unmetered());
    let count = builder
        .declare("test.count", &[], Some(&json!({"type": "natural"})), &[])
        .unwrap();
    let note = builder
        .declare("test.note", &[], Some(&json!({"type": "json"})), &[])
        .unwrap();
    let mut held = Values::default();
    let exact = |integer: &str| json!(format!("{EXACT}{integer}"));
    let value = held.read_json(&json!({
        "big": exact("123456789012345678901234567890"),
        "low": [exact("-99999999999999999999")],
    }));
    let mut graph = builder.graph();
    graph.state(count, &[Term::Natural(1 << 100)]).unwrap();
    graph.state(note, &[Term::Held(&held, value)]).unwrap();
    let text = round_trips(&builder.finish(&mut unmetered()).unwrap());
    assert!(text.contains("1267650600228229401496703205376"), "{text}");
    assert!(text.contains("123456789012345678901234567890"), "{text}");
    assert!(text.contains("-99999999999999999999"), "{text}");
}

#[test]
fn a_skipped_declaration_keeps_its_key() {
    let text = r#"{ "spec": "micro-sbom", "encoding": "macrograph", "version": 1,
      "declarations": [
        { "name": "x", "columns": ["later"] },
        { "name": "x", "columns": ["word"] }
      ],
      "graphs": [{ "x#0": [true], "x#1": ["a"] }] }"#;
    let document = read(text).unwrap();
    let skipped: Vec<&str> = document.skipped().iter().map(|skip| &*skip.at).collect();
    assert_eq!(skipped, ["declarations.0", "graphs.0.x#0"]);
    let again = round_trips(&document);
    assert!(again.contains("\"x\": [\"a\"]"), "{again}");
}

/// Dependencies of few packages on any others, themselves included, and
/// graphs of declared predicates of every term sort.
fn random_document(random: &mut Random) -> Document {
    let mut builder = Builder::new(&mut unmetered());
    let note = builder
        .declare_type(
            "note",
            &json!({"type": "object", "properties": {"n": {"type": "natural"}, "tags": {"type": "list", "items": {"type": "string"}}}, "required": ["n"]}),
            &[],
        )
        .unwrap();
    let declared = [
        builder
            .declare(
                "test.note",
                &[Sort::Workspace, Sort::Word, Sort::Dependency],
                Some(&json!({"ref": "note"})),
                &[note],
            )
            .unwrap(),
        builder
            .declare(
                "test.flag",
                &[Sort::Union(Union::NODE)],
                Some(&json!({"type": "true"})),
                &[],
            )
            .unwrap(),
        builder
            .declare("generatedBy", &[Sort::Word, Sort::Workspace], None, &[])
            .unwrap(),
        builder
            .declare(
                "workspaces",
                &[Sort::Group],
                Some(&json!({"type": "json"})),
                &[],
            )
            .unwrap(),
        builder
            .declare(
                "test.any",
                &[
                    Sort::Union(
                        Union::of(&[Sort::Word, Sort::Dependency, Sort::Group, Sort::Workspace])
                            .unwrap(),
                    ),
                    Sort::Union(Union::of(&[Sort::Workspace, Sort::Word]).unwrap()),
                ],
                None,
                &[],
            )
            .unwrap(),
    ];
    let packages = 1 + random.index(3);
    let count = 1 + random.index(7);
    let nodes: Vec<BNode> = (0..count)
        .map(|_| match random.below(5) {
            0 => {
                let node = builder.dependency().unwrap();
                let key = builder.word(&format!("m{}", random.index(2))).unwrap();
                builder
                    .define(MODULE, &[Term::Node(node), Term::Word(key)])
                    .unwrap();
                node
            }
            _ => {
                let name = format!("p{}", random.index(packages));
                package(&mut builder, &name)
            }
        })
        .collect();
    for &node in &nodes {
        for _ in 0..random.index(3) {
            define(
                &mut builder,
                DEPENDS_ON,
                &[node, nodes[random.index(count)]],
            );
        }
        if random.below(4) == 0 {
            define(&mut builder, UNRESOLVED, &[node]);
            if random.below(2) == 0 {
                define(&mut builder, INCOMPLETE, &[node]);
            }
        }
    }
    let groups: Vec<BNode> = (0..1 + random.index(3))
        .map(|at| {
            let group = builder.group().unwrap();
            named(&mut builder, group, &format!("g{at}"));
            for _ in 0..1 + random.index(2) {
                define(&mut builder, DIRECT, &[group, nodes[random.index(count)]]);
            }
            if random.below(3) == 0 {
                let (from, to) = (nodes[random.index(count)], nodes[random.index(count)]);
                define(&mut builder, REPLACED, &[group, from, to]);
            }
            if random.below(4) == 0 {
                define(&mut builder, UNRESOLVED, &[group]);
            }
            group
        })
        .collect();
    let keys: Vec<_> = ["m0", "m1", "x y", "\u{e9}", "t"]
        .iter()
        .map(|key| builder.word(key).unwrap())
        .collect();
    for _ in 0..1 + random.index(3) {
        let mut graph = builder.graph();
        let workspaces: Vec<u32> = (0..1 + random.index(2))
            .map(|_| graph.workspace())
            .collect();
        if random.below(3) != 0 {
            let tool = keys[keys.len() - 1];
            graph.state(TOOL, &[Term::Word(tool)]).unwrap();
        }
        for &workspace in &workspaces {
            let w = Term::Workspace(workspace);
            let key = keys[random.index(3)];
            graph
                .state(ROOT, &[Term::Workspace(workspace), Term::Word(key)])
                .unwrap();
            for &key in &keys[..2 + random.index(2)] {
                graph
                    .state(MEMBER, &[Term::Workspace(workspace), Term::Word(key)])
                    .unwrap();
                for &group in &groups {
                    if random.below(2) == 0 {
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
                }
                for &node in &nodes {
                    if random.below(3) == 0 {
                        let location = json!({"file": format!("f{}", random.index(2))});
                        graph
                            .state(
                                WRITTEN_AT,
                                &[
                                    Term::Workspace(workspace),
                                    Term::Word(key),
                                    Term::Node(node),
                                    Term::Value(&location),
                                ],
                            )
                            .unwrap();
                    }
                    if random.below(4) == 0 {
                        let tags: Vec<String> =
                            (0..random.index(3)).map(|at| format!("t{at}")).collect();
                        let note = json!({"n": random.below(1 << 40), "tags": tags});
                        graph
                            .state(
                                declared[0],
                                &[
                                    Term::Workspace(workspace),
                                    Term::Word(key),
                                    Term::Node(node),
                                    Term::Value(&note),
                                ],
                            )
                            .unwrap();
                    }
                }
            }
            if random.below(2) == 0 {
                let node = nodes[random.index(count)];
                graph.state(UNREACHED, &[w, Term::Node(node)]).unwrap();
            }
            if random.below(2) == 0 {
                graph
                    .state(
                        declared[2],
                        &[Term::Word(keys[2]), Term::Workspace(workspace)],
                    )
                    .unwrap();
            }
        }
        if random.below(2) == 0 {
            let node = if random.below(2) == 0 {
                nodes[random.index(count)]
            } else {
                groups[random.index(groups.len())]
            };
            graph
                .state(declared[1], &[Term::Node(node), Term::Value(&json!(true))])
                .unwrap();
        }
        for _ in 0..random.index(3) {
            let workspace = Term::Workspace(workspaces[random.index(workspaces.len())]);
            let any = match random.below(4) {
                0 => Term::Word(keys[random.index(keys.len())]),
                1 => Term::Node(nodes[random.index(count)]),
                2 => Term::Node(groups[random.index(groups.len())]),
                _ => Term::Workspace(workspaces[random.index(workspaces.len())]),
            };
            let either = match random.below(2) {
                0 => Term::Word(keys[random.index(keys.len())]),
                _ => workspace,
            };
            graph.state(declared[4], &[any, either]).unwrap();
        }
        if random.below(2) == 0 {
            let value =
                json!({"deep": [[1.5, null, false], {"\"q\"": "\n"}], "big": 12345678901234567u64});
            graph
                .state(declared[3], &[Term::Node(groups[0]), Term::Value(&value)])
                .unwrap();
        }
    }
    builder.finish(&mut unmetered()).unwrap()
}

#[test]
fn random_documents_round_trip() {
    let mut random = Random(11);
    for _ in 0..400 {
        round_trips(&random_document(&mut random));
    }
}

#[test]
fn declared_names_never_take_a_nest_or_built_in_key() {
    let mut random = Random(3);
    let text = (0..1000)
        .map(|_| round_trips(&random_document(&mut random)))
        .find(|text| text.contains("\"generatedBy#1\"") && text.contains("\"workspaces#0\""))
        .expect("a document declaring both");
    assert!(text.contains("\"name\": \"workspaces\""));
}

#[test]
fn a_huge_workspace_number_is_refused_not_allocated() {
    let text = r#"{ "spec": "micro-sbom", "encoding": "macrograph", "version": 1,
      "declarations": [{ "name": "at", "columns": ["word", "workspace"] }],
      "graphs": [{ "at": [["a", 4294967295]], "workspaces": [{}] }] }"#;
    let message = format!("{:?}", read(text).err().expect("refused"));
    assert!(
        message.contains("names workspace 4294967295 of 1"),
        "{message}"
    );
}

#[test]
fn a_graph_states_who_made_it_without_a_tool() {
    let mut builder = Builder::new(&mut unmetered());
    let advisory = builder
        .declare(
            "advisory",
            &[Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let guava = package(&mut builder, "pkg:maven/com.google.guava/guava@33.0.0-jre");
    let jimfs = package(&mut builder, "pkg:maven/com.google.jimfs/jimfs@1.3.0");
    let (host, id) = (json!({"name": "advisories"}), json!("ADVISORY-1"));
    let mut graph = builder.graph();
    graph.state(GENERATED_BY, &[Term::Value(&host)]).unwrap();
    for node in [guava, jimfs] {
        graph
            .state(advisory, &[Term::Node(node), Term::Value(&id)])
            .unwrap();
    }
    let text = round_trips(&builder.finish(&mut unmetered()).unwrap());
    assert!(
        text.contains("\"generatedBy\": [{ \"name\": \"advisories\" }]"),
        "{text}"
    );
    assert!(!text.contains("\"tool\""), "{text}");
}

#[test]
fn covered_facts_are_written_in_full() {
    let mut builder = Builder::new(&mut unmetered());
    let note = builder
        .declare(
            "test.note",
            &[Sort::Workspace, Sort::Word, Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let used = builder
        .declare(
            "test.used",
            &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let a = package(&mut builder, "a");
    let b = package(&mut builder, "b");
    define(&mut builder, DEPENDS_ON, &[a, b]);
    let group = builder.group().unwrap();
    named(&mut builder, group, "main");
    define(&mut builder, DIRECT, &[group, a]);
    let value = json!("v");
    let member = builder.word("m").unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(
            GROUP,
            &[
                Term::Workspace(workspace),
                Term::Word(member),
                Term::Node(group),
            ],
        )
        .unwrap();
    for node in [a, b] {
        let (w, m) = (Term::Workspace(workspace), Term::Word(member));
        graph
            .state(note, &[w, m, Term::Node(node), Term::Value(&value)])
            .unwrap();
        let (w, m) = (Term::Workspace(workspace), Term::Word(member));
        graph
            .state(
                used,
                &[
                    w,
                    m,
                    Term::Node(group),
                    Term::Node(node),
                    Term::Value(&value),
                ],
            )
            .unwrap();
    }
    let document = builder.finish(&mut unmetered()).unwrap();
    let graph = document.graphs().next().unwrap();
    let covered = graph
        .relations()
        .filter(|(_, relation)| {
            relation
                .covered()
                .is_some_and(|cover| !cover.tuples.is_empty())
        })
        .count();
    assert_eq!(covered, 2);
    let text = round_trips(&document);
    assert!(
        text.contains("\"test.used\": [[0, 0, \"v\"], [0, 1, \"v\"]]"),
        "{text}"
    );
}

#[test]
fn a_text_that_changes_between_passes_is_refused() {
    struct Growing(Cursor<Vec<u8>>);
    impl Read for Growing {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(into)
        }
    }
    impl Seek for Growing {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.0.get_mut().push(b' ');
            self.0.seek(to)
        }
    }
    let input = Growing(Cursor::new(SPEC_EXAMPLE.as_bytes().to_vec()));
    let message = format!("{:?}", super::read_from(input, &mut unmetered()).err());
    assert!(message.contains("changed while it was read"), "{message}");
}
