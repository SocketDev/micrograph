use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use rustc_hash::FxHashMap as HashMap;
use serde_json::Value as Json;

use crate::bridge::{
    EngineOverlays, Named, Of, Overlaid, Sink, Stated, bridge, bridge_store, state,
};
use crate::facts::predicates::{DIRECT, MODULE, PACKAGE, ROOT};
use crate::facts::{
    BNode, Builder, Document, Place, Predicate, PredicateId, Relation, Sort, TypeId, Union,
};
use crate::graph::records::Records;
use crate::overlay::error::Refusal;
use crate::overlay::load::{LoadOptions, Loaded, load};
use crate::overlay::registry::{Declaration, Registry};
use crate::overlay::trees::TreeMeter;
use crate::overlay::types::{Type, ValueType};
use crate::overlay::write::beneath::Beneath;
use crate::overlay::write::held::Held;
use crate::query::overlays::{Overlays, ValuesBuilder};
use crate::spec::Spec;
use crate::store::{Numbering, Store};
use crate::util::js::canonical_json;
use crate::work::Done;
use crate::work::{Fail, Meter, Work, unmetered};

#[derive(Clone, PartialEq, Eq, Hash)]
enum Item {
    Word(u32),
    Node(BNode),
    Workspace(u32),
    Value(String),
}

type Fact = (PredicateId, Vec<Item>);

// Facts as stated, nodes as made: a sink that only lists.
struct Listing {
    predicates: Vec<Predicate>,
    // Each predicate's name as listed: a declared one's with its columns and type.
    labels: Vec<String>,
    words: Vec<String>,
    word_ids: HashMap<String, u32>,
    types: Vec<String>,
    // Compiles each type as the real builder does, under its own numbers.
    compiler: Builder,
    compiled: Vec<TypeId>,
    dependencies: u32,
    groups: u32,
    define: Vec<Fact>,
    graphs: Vec<(u32, Vec<Fact>)>,
}

fn sort_name(sort: &Sort) -> &'static str {
    match sort {
        Sort::Word => "word",
        Sort::Dependency => "dependency",
        Sort::Group => "group",
        Sort::Union(_) => "union",
        Sort::Workspace => "workspace",
        Sort::Value(_) => "value",
    }
}

fn context(subject: &str) -> Vec<Sort> {
    use Sort::{Dependency, Group, Word, Workspace};
    match subject {
        "producer" => vec![],
        "workspace" => vec![Workspace],
        "member" => vec![Workspace, Word],
        "group" => vec![Workspace, Word, Group],
        "use" => vec![Workspace, Word, Group, Dependency],
        "memberDependency" => vec![Workspace, Word, Dependency],
        "package" | "producerPackage" => vec![Word],
        other => panic!("no subject kind {other}"),
    }
}

impl Listing {
    // The core predicates and the registry's built-in overlays.
    fn new(built_ins: &Registry) -> Listing {
        use Sort::{Dependency, Group, Word, Workspace};
        let node = || Sort::Union(Union::NODE);
        let mut listing = Listing {
            predicates: Vec::new(),
            labels: Vec::new(),
            words: Vec::new(),
            word_ids: HashMap::default(),
            types: Vec::new(),
            compiler: Builder::new(&mut unmetered()),
            compiled: Vec::new(),
            dependencies: 0,
            groups: 0,
            define: Vec::new(),
            graphs: Vec::new(),
        };
        let core: [(&str, Vec<Sort>, Place); 16] = [
            ("package", vec![Dependency, Word], Place::Define),
            ("module", vec![Dependency, Word], Place::Define),
            ("dependsOn", vec![Dependency, Dependency], Place::Define),
            ("name", vec![Group, Word], Place::Define),
            ("direct", vec![Group, Dependency], Place::Define),
            (
                "replaced",
                vec![Group, Dependency, Dependency],
                Place::Define,
            ),
            ("unresolved", vec![node()], Place::Define),
            ("incomplete", vec![node()], Place::Define),
            ("tool", vec![Word], Place::Graph),
            ("source", vec![Word], Place::Graph),
            ("run", vec![Word], Place::Graph),
            ("member", vec![Workspace, Word], Place::Graph),
            ("root", vec![Workspace, Word], Place::Graph),
            ("memberPackage", vec![Workspace, Word, Word], Place::Graph),
            ("group", vec![Workspace, Word, Group], Place::Graph),
            ("unreached", vec![Workspace, Dependency], Place::Graph),
        ];
        for (name, columns, place) in core {
            listing.add(name, columns, place, true, name.to_string());
        }
        for (name, declaration) in &built_ins.entries {
            if let Declaration::Overlay { subject, value, .. } = declaration {
                let name = predicate_of(name);
                let mut columns = context(subject);
                columns.push(Sort::Value(value.clone()));
                listing.add(name, columns, Place::Graph, true, name.to_string());
            }
        }
        listing
    }

    fn add(&mut self, name: &str, columns: Vec<Sort>, place: Place, built_in: bool, label: String) {
        self.predicates.push(Predicate {
            name: name.into(),
            columns: columns.into(),
            place,
            built_in,
        });
        self.labels.push(label);
    }

    fn compiled_uses(&self, uses: &[TypeId]) -> Vec<TypeId> {
        uses.iter().map(|&at| self.compiled[at as usize]).collect()
    }

    fn uses(&self, uses: &[TypeId]) -> String {
        let mut labels: Vec<&String> = uses.iter().map(|&at| &self.types[at as usize]).collect();
        labels.sort_unstable();
        format!("{labels:?}")
    }

    fn terms(&mut self, of: &[Of<'_, u32>]) -> Vec<Item> {
        of.iter()
            .map(|term| match *term {
                Of::Word(word) => Item::Word(word),
                Of::Node(node) => Item::Node(node),
                Of::Workspace(workspace) => Item::Workspace(workspace),
                Of::Value(value) => {
                    let values = self.compiler.values_mut();
                    let id = values.json(value);
                    Item::Value(values.canonical(id))
                }
                Of::Natural(natural) => Item::Value(natural.to_string()),
                Of::Held(held, value) => {
                    let values = self.compiler.values_mut();
                    let id = values.copy(held, value);
                    Item::Value(values.canonical(id))
                }
            })
            .collect()
    }
}

impl Sink for Listing {
    type Word = u32;

    fn predicates(&self) -> &[Predicate] {
        &self.predicates
    }

    fn predicate(&self, name: &str) -> Option<PredicateId> {
        let built_in =
            |at: usize| self.predicates[at].built_in && &*self.predicates[at].name == name;
        (0..self.predicates.len())
            .find(|&at| built_in(at))
            .map(|at| at as PredicateId)
    }

    fn declare_type(&mut self, name: &str, value_type: &Json, uses: &[TypeId]) -> Done<TypeId> {
        let label = format!("{name}={}{}", canonical_json(value_type), self.uses(uses));
        let at = match self.types.iter().position(|known| *known == label) {
            Some(at) => at,
            None => {
                let uses = self.compiled_uses(uses);
                let compiled = self.compiler.declare_type(name, value_type, &uses)?;
                self.types.push(label);
                self.compiled.push(compiled);
                self.types.len() - 1
            }
        };
        Ok(at as TypeId)
    }

    fn declare(
        &mut self,
        name: &str,
        columns: &[Sort],
        value_type: &Json,
        uses: &[TypeId],
    ) -> Done<PredicateId> {
        let sorts: Vec<&str> = columns.iter().map(sort_name).collect();
        let label = format!(
            "{name}{sorts:?}{}{}",
            canonical_json(value_type),
            self.uses(uses)
        );
        if let Some(at) = self.labels.iter().position(|known| *known == label) {
            return Ok(at as PredicateId);
        }
        let uses = self.compiled_uses(uses);
        let mut columns = columns.to_vec();
        columns.push(Sort::Value(self.compiler.compile(value_type, name, &uses)?));
        self.add(name, columns, Place::Graph, false, label);
        Ok(self.predicates.len() as PredicateId - 1)
    }

    fn word(&mut self, text: &str) -> Done<u32> {
        let next = self.words.len() as u32;
        let id = *self.word_ids.entry(text.to_string()).or_insert(next);
        if id == next {
            self.words.push(text.to_string());
        }
        Ok(id)
    }

    fn dependency(&mut self) -> Done<BNode> {
        self.dependencies += 1;
        Ok(BNode::Dependency(self.dependencies - 1))
    }

    fn group(&mut self) -> Done<BNode> {
        self.groups += 1;
        Ok(BNode::Group(self.groups - 1))
    }

    fn define(&mut self, predicate: PredicateId, terms: &[Of<'_, u32>]) -> Done<()> {
        assert_eq!(self.predicates[predicate as usize].place, Place::Define);
        let terms = self.terms(terms);
        self.define.push((predicate, terms));
        Ok(())
    }

    fn graph(&mut self) -> u32 {
        self.graphs.push((0, Vec::new()));
        self.graphs.len() as u32 - 1
    }

    fn workspace(&mut self, graph: u32) -> u32 {
        let workspaces = &mut self.graphs[graph as usize].0;
        *workspaces += 1;
        *workspaces - 1
    }

    fn state(&mut self, graph: u32, predicate: PredicateId, terms: &[Of<'_, u32>]) -> Done<()> {
        assert_eq!(self.predicates[predicate as usize].place, Place::Graph);
        let terms = self.terms(terms);
        self.graphs[graph as usize].1.push((predicate, terms));
        Ok(())
    }
}

fn type_label(value: &Type) -> String {
    let (json, named) = value.json().expect("a value type");
    let json: Json = serde_json::from_str(&json.text()).expect("JSON");
    let mut uses: Vec<String> = named
        .iter()
        .map(|(name, named)| {
            let ValueType::Named { value, .. } = &**named else {
                panic!("a named type");
            };
            format!("{name}={}", type_label(value))
        })
        .collect();
    uses.sort_unstable();
    format!("{}{uses:?}", canonical_json(&json))
}

fn listed(document: &Document, built_ins: &Registry) -> Listing {
    let mut listing = Listing::new(built_ins);
    listing.words = document.words().iter().map(str::to_string).collect();
    listing.dependencies = document.dependencies();
    listing.groups = document.groups();
    let dependencies = document.dependencies();
    let predicates: Vec<PredicateId> = document
        .predicates()
        .iter()
        .map(|predicate| {
            if predicate.built_in {
                return listing.predicate(&predicate.name).expect("a built-in");
            }
            let mut sorts = Vec::new();
            let mut value = String::new();
            for sort in &predicate.columns {
                match sort {
                    Sort::Value(of) => value = type_label(of),
                    other => sorts.push(sort_name(other)),
                }
            }
            let label = format!("{}{sorts:?}{value}", predicate.name);
            match listing.labels.iter().position(|known| *known == label) {
                Some(at) => at as PredicateId,
                None => {
                    listing.add(&predicate.name, Vec::new(), Place::Graph, false, label);
                    listing.labels.len() as PredicateId - 1
                }
            }
        })
        .collect();
    let mut expander = document.expander();
    let mut facts = |predicate: PredicateId, relation: Relation<'_>| -> Vec<Fact> {
        let columns = &document.predicates()[predicate as usize].columns;
        let mut facts = Vec::with_capacity(relation.len());
        expander.each_fact(relation, |tuple| {
            let items = tuple
                .iter()
                .zip(columns.iter())
                .map(|(&term, sort)| match sort.split(term) {
                    (Sort::Word, term) => Item::Word(term),
                    (Sort::Workspace, term) => Item::Workspace(term),
                    (Sort::Value(_), term) => Item::Value(document.values().canonical(term)),
                    (Sort::Group, term) if sort.same(&Sort::Group) => {
                        Item::Node(BNode::Group(term - dependencies))
                    }
                    (Sort::Group, term) => Item::Node(BNode::Group(term)),
                    (Sort::Dependency, term) => Item::Node(BNode::Dependency(term)),
                    (Sort::Union(_), _) => unreachable!("a term has one sort"),
                })
                .collect();
            facts.push((predicates[predicate as usize], items));
        });
        facts
    };
    for predicate in 0..document.predicates().len() as PredicateId {
        listing
            .define
            .extend(facts(predicate, document.define(predicate)));
    }
    for graph in document.graphs() {
        let mut stated = Vec::new();
        for (predicate, relation) in graph.relations() {
            stated.extend(facts(predicate, relation));
        }
        listing.graphs.push((graph.workspaces(), stated));
    }
    listing
}

// Two listings' facts with nodes named by their class under §5's refinement
// over both at once, and each graph's workspaces by what its facts say of them.
fn rendered(listings: [&Listing; 2]) -> [(BTreeSet<String>, Vec<Vec<String>>); 2] {
    type Node = (usize, BNode);
    let mut color: HashMap<Node, usize> = HashMap::default();
    let mut facts: HashMap<Node, Vec<(String, Vec<Item>)>> = HashMap::default();
    for (at, listing) in listings.iter().enumerate() {
        for node in (0..listing.dependencies)
            .map(BNode::Dependency)
            .chain((0..listing.groups).map(BNode::Group))
        {
            facts.entry((at, node)).or_default();
        }
        for (predicate, items) in &listing.define {
            let Some(Item::Node(node)) = items.first() else {
                panic!("an identifying fact names its node first");
            };
            let label = listing.labels[*predicate as usize].clone();
            facts
                .entry((at, *node))
                .or_default()
                .push((label, items[1..].to_vec()));
        }
    }
    let word = |at: usize, item: &Item| match item {
        Item::Word(word) => listings[at].words[*word as usize].clone(),
        _ => unreachable!(),
    };
    let mut classes = 0;
    loop {
        let mut signatures: BTreeMap<(String, BTreeSet<String>), Vec<Node>> = BTreeMap::new();
        for (&(at, node), stated) in &facts {
            let kind = match node {
                BNode::Dependency(_) => "dependency",
                BNode::Group(_) => "group",
            };
            let of = color
                .get(&(at, node))
                .map_or(String::new(), usize::to_string);
            let listed = stated
                .iter()
                .map(|(label, items)| {
                    let items: Vec<String> = items
                        .iter()
                        .map(|item| match item {
                            Item::Node(node) => {
                                format!("n{}", color.get(&(at, *node)).unwrap_or(&0))
                            }
                            Item::Word(_) => format!("{:?}", word(at, item)),
                            _ => unreachable!(),
                        })
                        .collect();
                    format!("{label}({})", items.join(","))
                })
                .collect();
            signatures
                .entry((format!("{kind}{of}"), listed))
                .or_default()
                .push((at, node));
        }
        let count = signatures.len();
        for (class, (_, nodes)) in signatures.into_iter().enumerate() {
            for node in nodes {
                color.insert(node, class);
            }
        }
        if count == classes {
            break;
        }
        classes = count;
    }
    let render = |at: usize, (predicate, items): &Fact, workspaces: &dyn Fn(u32) -> String| {
        let listing = listings[at];
        let items: Vec<String> = items
            .iter()
            .map(|item| match item {
                Item::Word(word) => format!("{:?}", listing.words[*word as usize]),
                Item::Node(node) => format!("n{}", color[&(at, *node)]),
                Item::Workspace(workspace) => workspaces(*workspace),
                Item::Value(text) => text.clone(),
            })
            .collect();
        format!(
            "{}({})",
            listing.labels[*predicate as usize],
            items.join(",")
        )
    };
    [0, 1].map(|at| {
        let listing = listings[at];
        let define = listing
            .define
            .iter()
            .map(|fact| render(at, fact, &|_| unreachable!()))
            .collect();
        let mut graphs: Vec<Vec<String>> = listing
            .graphs
            .iter()
            .filter(|(_, facts)| !facts.is_empty())
            .map(|(workspaces, facts)| {
                let mut named: Vec<(Vec<String>, u32)> = (0..*workspaces)
                    .map(|workspace| {
                        let own = |of: u32| match of == workspace {
                            true => "_".to_string(),
                            false => "?".to_string(),
                        };
                        let mut about: Vec<String> = facts
                            .iter()
                            .filter(|(_, items)| items.contains(&Item::Workspace(workspace)))
                            .map(|fact| render(at, fact, &own))
                            .collect();
                        about.sort();
                        about.dedup();
                        (about, workspace)
                    })
                    .collect();
                named.sort();
                let mut number = vec![0; *workspaces as usize];
                for (rank, (_, workspace)) in named.iter().enumerate() {
                    number[*workspace as usize] = rank;
                }
                let names = |workspace: u32| format!("w{}", number[workspace as usize]);
                let set: BTreeSet<String> =
                    facts.iter().map(|fact| render(at, fact, &names)).collect();
                set.into_iter().collect()
            })
            .collect();
        graphs.sort();
        (define, graphs)
    })
}

// The facts a macrograph states (§3a), read from its JSON alone.
struct Reference<'a> {
    sink: &'a mut Listing,
    keys: HashMap<String, (PredicateId, bool)>,
    packages: Option<u32>,
}

fn texts(value: &Json) -> &str {
    value.as_str().expect("a string")
}

fn list(value: &Json) -> &[Json] {
    value.as_array().map_or(&[], Vec::as_slice)
}

impl Reference<'_> {
    fn of(macrograph: &Json, built_ins: &Registry, sink: &mut Listing) {
        let mut keys = HashMap::default();
        for (name, declaration) in &built_ins.entries {
            if let Declaration::Overlay { repeatable, .. } = declaration {
                let named = predicate_of(name);
                let predicate = sink.predicate(named).expect("a built-in");
                keys.insert(name.clone(), (predicate, *repeatable));
            }
        }
        let declarations = list(&macrograph["declarations"]);
        let overlay = |at: usize| declarations[at].get("subject").is_some();
        for (at, declared) in declarations.iter().enumerate() {
            if !overlay(at) {
                continue;
            }
            let name = texts(&declared["name"]);
            let alike = (0..declarations.len())
                .filter(|&other| overlay(other) && texts(&declarations[other]["name"]) == name)
                .count();
            let key = match keys.contains_key(name) || alike > 1 {
                true => format!("{name}#{at}"),
                false => name.to_string(),
            };
            let uses = Reference::types(declarations, &declared["uses"], sink);
            let columns = context(texts(&declared["subject"]));
            let predicate = sink
                .declare(name, &columns, &declared["value"], &uses)
                .expect("a declared predicate");
            let repeatable = declared["repeatable"].as_bool().unwrap_or(false);
            keys.insert(key, (predicate, repeatable));
        }
        let mut reference = Reference {
            sink,
            keys,
            packages: None,
        };
        for producer in list(&macrograph["producers"]) {
            reference.producer(producer);
        }
        for package in list(&macrograph["packages"]) {
            let graph = match reference.packages {
                Some(graph) => graph,
                None => *reference.packages.insert(reference.sink.graph()),
            };
            let id = reference.word(&package["package"]["id"]);
            reference.values(package, graph, &[Of::Word(id)]);
        }
    }

    fn types(declarations: &[Json], uses: &Json, sink: &mut Listing) -> Vec<TypeId> {
        list(uses)
            .iter()
            .map(|at| {
                let declared = &declarations[at.as_u64().expect("an index") as usize];
                let uses = Reference::types(declarations, &declared["uses"], sink);
                sink.declare_type(texts(&declared["name"]), &declared["value"], &uses)
                    .expect("a type")
            })
            .collect()
    }

    fn word(&mut self, text: &Json) -> u32 {
        self.sink.word(texts(text)).expect("a word")
    }

    fn state(&mut self, graph: u32, predicate: &str, terms: &[Of<'_, u32>]) {
        let predicate = self.sink.predicate(predicate).expect("a predicate");
        self.sink.state(graph, predicate, terms).expect("a fact");
    }

    fn define(&mut self, predicate: &str, terms: &[Of<'_, u32>]) {
        let predicate = self.sink.predicate(predicate).expect("a predicate");
        self.sink.define(predicate, terms).expect("a fact");
    }

    fn flags(&mut self, object: &Json, node: BNode) {
        for flag in ["unresolved", "incomplete"] {
            if object.get(flag).is_some() {
                self.define(flag, &[Of::Node(node)]);
            }
        }
    }

    fn values(&mut self, object: &Json, graph: u32, context: &[Of<'_, u32>]) {
        for (member, claims) in [("overlays", false), ("claims", true)] {
            if let Some(Json::Object(values)) = object.get(member) {
                self.keyed(values, "", claims, graph, context);
            }
        }
    }

    fn keyed(
        &mut self,
        values: &serde_json::Map<String, Json>,
        namespace: &str,
        claims: bool,
        graph: u32,
        context: &[Of<'_, u32>],
    ) {
        for (key, value) in values {
            let key = format!("{namespace}{key}");
            let Some(&(predicate, repeatable)) = self.keys.get(&key) else {
                let Json::Object(inner) = value else {
                    panic!("no overlay {key}");
                };
                self.keyed(inner, &format!("{key}."), claims, graph, context);
                continue;
            };
            let each: Vec<&Json> = match claims || repeatable {
                true => list(value).iter().collect(),
                false => vec![value],
            };
            for value in each {
                let mut terms = context.to_vec();
                terms.push(Of::Value(value));
                self.sink.state(graph, predicate, &terms).expect("a fact");
            }
        }
    }

    fn producer(&mut self, producer: &Json) {
        let graph = self.sink.graph();
        for field in ["tool", "source", "run"] {
            if let Some(text) = producer.get(field) {
                let word = self.word(text);
                self.state(graph, field, &[Of::Word(word)]);
            }
        }
        for workspace in list(&producer["workspaces"]) {
            self.workspace(workspace, graph);
        }
        self.values(producer, graph, &[]);
    }

    fn package(&mut self, package: &Json, graph: u32) -> Of<'static, u32> {
        let id = self.word(&package["id"]);
        self.values(package, graph, &[Of::Word(id)]);
        Of::Word(id)
    }

    fn workspace(&mut self, workspace: &Json, graph: u32) {
        let local = Of::Workspace(self.sink.workspace(graph));
        let entries = list(&workspace["dependencies"]);
        let nodes: Vec<BNode> = entries
            .iter()
            .map(|_| self.sink.dependency().expect("a node"))
            .collect();
        let node = |index: &Json| Of::Node(nodes[index.as_u64().expect("an index") as usize]);
        for (entry, &dependency) in entries.iter().zip(&nodes) {
            let of = Of::Node(dependency);
            if let Some(package) = entry.get("package") {
                let id = self.package(package, graph);
                self.define("package", &[of, id]);
            }
            if let Some(key) = entry.get("member") {
                let key = Of::Word(self.word(key));
                self.define("module", &[of, key]);
            }
            for child in list(&entry["dependsOn"]) {
                self.define("dependsOn", &[of, node(child)]);
            }
            self.flags(entry, dependency);
        }
        let root = Of::Word(self.word(&workspace["root"]));
        self.state(graph, "root", &[local, root]);
        for member in list(&workspace["members"]) {
            let key = Of::Word(self.word(&member["key"]));
            self.state(graph, "member", &[local, key]);
            if let Some(package) = member.get("package") {
                let id = self.package(package, graph);
                self.state(graph, "memberPackage", &[local, key, id]);
            }
            for group in list(&member["dependencyGroups"]) {
                let at = self.sink.group().expect("a node");
                let of = Of::Node(at);
                let name = Of::Word(self.word(&group["name"]));
                self.define("name", &[of, name]);
                for direct in list(&group["direct"]) {
                    self.define("direct", &[of, node(direct)]);
                }
                for replacement in list(&group["replacements"]) {
                    let ends = [node(&replacement["from"]), node(&replacement["to"])];
                    self.define("replaced", &[of, ends[0], ends[1]]);
                }
                self.flags(group, at);
                self.state(graph, "group", &[local, key, of]);
                self.values(group, graph, &[local, key, of]);
                for used in list(&group["uses"]) {
                    self.values(used, graph, &[local, key, of, node(&used["dependency"])]);
                }
            }
            self.values(member, graph, &[local, key]);
            for dependency in list(&member["dependencies"]) {
                let terms = [local, key, node(&dependency["dependency"])];
                self.values(dependency, graph, &terms);
            }
        }
        for unreached in list(&workspace["unreached"]) {
            self.state(graph, "unreached", &[local, node(unreached)]);
        }
        self.values(workspace, graph, &[local]);
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus() -> PathBuf {
    std::env::var_os("MICROGRAPH_CORPUS")
        .map_or_else(|| root().join("corpus"), |dir| root().join(dir))
}

fn read(at: PathBuf) -> String {
    fs::read_to_string(&at).unwrap_or_else(|problem| panic!("{}: {problem}", at.display()))
}

fn source(path: &str) -> String {
    read(root().join(path))
}

fn corpus_source(path: &str) -> String {
    read(corpus().join(path))
}

fn subjects() -> Vec<String> {
    let described: Json =
        serde_json::from_str(&corpus_source("specs/micro-sbom.json")).expect("a spec");
    let subjects = described["subjects"].as_object().expect("subjects");
    subjects.keys().cloned().collect()
}

fn registry(sets: &[String]) -> Registry {
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    Registry::compile(&sets, &subjects()).expect("a registry")
}

fn built_ins() -> Registry {
    registry(&[
        source("src/overlay/micro-sbom-overlays.json"),
        source("src/cyclonedx/cyclonedx-overlays.json"),
        source("src/spdx/spdx-overlays.json"),
    ])
}

fn corpus_registry(name: &str) -> Registry {
    let mut sets = vec![source("src/overlay/micro-sbom-overlays.json")];
    if name != "micro-sbom" {
        sets.push(corpus_source(&format!("registries/{name}.json")));
    }
    registry(&sets)
}

fn spec() -> Arc<Spec> {
    Arc::new(Spec::compile(&corpus_source("specs/micro-sbom.json")).expect("a spec"))
}

struct Opened {
    store: Store,
    numbering: Arc<Numbering>,
    records: Records,
    loaded: Loaded,
}

fn opened(spec: &Arc<Spec>, document: &str, registry: &Registry) -> Opened {
    let mut store = Store::new(spec.clone());
    let numbering = store.load(document.as_bytes()).expect("a document");
    let records = Records::parse(spec, document.as_bytes()).expect("records");
    let loaded = load(
        spec.clone(),
        document.as_bytes(),
        Arc::new(records.clone()),
        registry,
        built_ins(),
        LoadOptions::default(),
    )
    .unwrap_or_else(|refusal| panic!("overlays: {}", refused(refusal)));
    Opened {
        store,
        numbering,
        records,
        loaded,
    }
}

fn macrograph(spec: &Spec, document: &str, registry: &Registry, opened: &mut Opened) -> Json {
    let mut held = Held::new(registry, built_ins()).expect("overlays");
    let named = |record: &Json| -> Json {
        let record = record.as_object().expect("a declaration");
        let names = &spec.declarations.keys;
        let named = record.iter().map(|(key, value)| {
            let (name, _) = names.iter().find(|(_, of)| of == key).expect("a member");
            (name.clone(), value.clone())
        });
        Json::Object(named.collect())
    };
    let json: Json = serde_json::from_str(document).expect("JSON");
    let block = match &json[&spec.declarations.key] {
        Json::Array(records) => Json::Array(records.iter().map(named).collect()).to_string(),
        _ => "[]".to_string(),
    };
    let loaded = &mut opened.loaded;
    let mut pairs = Vec::new();
    for at in 0..loaded.overlays.len() {
        let key = loaded.overlays[at].key.clone();
        let owner = loaded.owners.owner(&key).expect("an owner");
        let overlay = match owner.registered {
            true => held.overlay(&key).expect("an overlay"),
            false => {
                let index = owner
                    .declared
                    .as_ref()
                    .and_then(|declared| loaded.owners.declaration_index(declared));
                let name = owner.name.clone();
                let declaration = index.map(|at| (block.as_str(), at));
                held.own(&key, &name, declaration, &opened.store)
                    .expect("an overlay")
            }
        };
        pairs.push((overlay, at));
    }
    let beneath = Beneath {
        loaded,
        numbering: &opened.numbering,
        overlays: &pairs,
    };
    let (mut text, _) = held
        .macrograph(
            &mut opened.store,
            TreeMeter::new(f64::INFINITY),
            Some(beneath),
            None,
        )
        .unwrap_or_else(|refusal| panic!("a macrograph: {refusal:?}"));
    let text = text
        .text(&mut held, Some(&mut opened.loaded))
        .unwrap_or_else(|refusal| panic!("a macrograph: {refusal:?}"));
    serde_json::from_str(&text).expect("a macrograph is JSON")
}

// The overlays the registry declares, as an engine holds them:
// each subject's positions with its values' text.
fn engine_overlays(loaded: &mut Loaded) -> (Overlays, Vec<usize>) {
    let mut overlays = Overlays {
        present: true,
        ..Overlays::default()
    };
    let mut held = Vec::new();
    for at in 0..loaded.overlays.len() {
        let key = loaded.overlays[at].key.clone();
        let owner = loaded.owners.owner(&key).expect("an owner");
        if !owner.registered {
            continue;
        }
        let Declaration::Overlay { value, .. } = &owner.spec else {
            panic!("an overlay");
        };
        overlays.declared.insert(
            key.clone(),
            (loaded.overlays[at].kind.clone(), value.clone()),
        );
        let mut values = ValuesBuilder::default();
        loaded
            .each_at(at, &mut |pool, path, held| {
                for &value in held {
                    values.push_pooled(path, pool, value);
                }
                Ok(())
            })
            .unwrap_or_else(|refusal| panic!("values: {}", refused(refusal)));
        overlays.values.insert(key, Arc::new(values.done()));
        held.push(at);
    }
    held.sort_by_key(|&at| loaded.overlays[at].key.clone());
    (overlays, held)
}

// Some of the overlays loaded, in order of key as an engine's are.
struct Only<'a> {
    loaded: &'a mut Loaded,
    at: Vec<usize>,
}

impl Overlaid for Only<'_> {
    fn stated(&self) -> Done<Vec<crate::bridge::Stated>> {
        let mut all: Vec<Option<_>> = self.loaded.stated()?.into_iter().map(Some).collect();
        Ok(self
            .at
            .iter()
            .map(|&at| all[at].take().expect("once"))
            .collect())
    }

    fn each_value(
        &mut self,
        at: usize,
        visit: &mut dyn FnMut(&[i32], &Json) -> Done<()>,
    ) -> crate::overlay::error::Read<()> {
        Overlaid::each_value(self.loaded, self.at[at], visit)
    }
}

fn predicate_of(overlay: &str) -> &str {
    match overlay {
        "declarations" => "declaredAt",
        "producer" => "generatedBy",
        name => name,
    }
}

fn listing_of(
    spec: &Spec,
    records: &Records,
    overlaid: &mut dyn Overlaid,
) -> Result<Listing, String> {
    let mut listing = Listing::new(&built_ins());
    match state(spec, records, overlaid, &mut listing, &mut unmetered()) {
        Ok(_) => Ok(listing),
        Err(refusal) => Err(refused(refusal)),
    }
}

fn listed_whole(spec: &Spec, opened: &mut Opened) -> Listing {
    listing_of(spec, &opened.records, &mut opened.loaded).expect("a listing")
}

fn differs(found: &Listing, expected: &Listing) -> Option<String> {
    let [found, expected] = rendered([found, expected]);
    if found == expected {
        return None;
    }
    let only = |x: &BTreeSet<String>, y: &BTreeSet<String>| x.difference(y).next().cloned();
    if found.0 != expected.0 {
        return Some(format!(
            "define: bridged only {:?}, macrograph only {:?}",
            only(&found.0, &expected.0),
            only(&expected.0, &found.0)
        ));
    }
    Some(format!(
        "graphs:\n  bridged    {:?}\n  macrograph {:?}",
        found.1, expected.1
    ))
}

// The number of overlays compared through an engine's.
fn check(name: &str, document: &str, registry: &Registry, failed: &mut Vec<String>) -> usize {
    let spec = spec();
    let mut opened = opened(&spec, document, registry);
    let macrograph = macrograph(&spec, document, registry, &mut opened);
    let built_ins = built_ins();
    let mut expected = Listing::new(&built_ins);
    Reference::of(&macrograph, &built_ins, &mut expected);
    match listing_of(&spec, &opened.records, &mut opened.loaded) {
        Ok(found) => {
            if let Some(difference) = differs(&found, &expected) {
                failed.push(format!("{name}: {difference}"));
            }
        }
        Err(refusal) => failed.push(format!("{name} listed: {refusal}")),
    }
    let runs = [
        (
            "built",
            bridge(&spec, &opened.records, &mut opened.loaded, &mut unmetered()),
        ),
        (
            "stored",
            bridge_store(
                &opened.store,
                &opened.numbering,
                &mut opened.loaded,
                &mut unmetered(),
            ),
        ),
    ];
    for (via, run) in runs {
        match run {
            Ok(bridged) => {
                if let Some(broken) = misnumbered(&spec, &opened.records, &bridged) {
                    failed.push(format!("{name} {via} numbered: {broken}"));
                }
                let built = listed(&bridged.document, &built_ins);
                if let Some(difference) = differs(&built, &expected) {
                    failed.push(format!("{name} {via}: {difference}"));
                }
            }
            Err(refusal) => failed.push(format!("{name} {via}: {}", refused(refusal))),
        }
    }
    let (held, at) = engine_overlays(&mut opened.loaded);
    let compared = at.len();
    let mut engine = EngineOverlays::new(&held, &built_ins);
    let from_engine = listing_of(&spec, &opened.records, &mut engine);
    let mut only = Only {
        loaded: &mut opened.loaded,
        at,
    };
    let from_loaded = listing_of(&spec, &opened.records, &mut only);
    match (from_engine, from_loaded) {
        (Ok(from_engine), Ok(from_loaded)) => {
            if let Some(difference) = differs(&from_engine, &from_loaded) {
                failed.push(format!("{name} from the engine's overlays: {difference}"));
            }
        }
        (from_engine, from_loaded) => failed.push(format!(
            "{name} from the engine's overlays: {:?} beside {:?}",
            from_engine.err(),
            from_loaded.err()
        )),
    }
    compared
}

// Where `bridged`'s maps disagree with its document: a dependency's package
// or member, a group's direct dependency or a workspace's root not where the
// maps put them.
fn misnumbered(spec: &Spec, records: &Records, bridged: &crate::bridge::Bridged) -> Option<String> {
    let document = &bridged.document;
    let kind = |name: &str| spec.kind_named(name).expect("a kind") as i32;
    let slot = |of: &str, role: &str| spec.kinds[kind(of) as usize].role(role).expect("a slot");
    let text = |at: i32, of: &str, field: &str| {
        let column = spec.kinds[kind(of) as usize].field(field).expect("a field");
        records.resolve(records.symbol(at, column).expect("a string"))
    };
    let holds = |relation: Relation<'_>, tuple: &[u32]| {
        let mut held = false;
        document.each_fact(relation, |fact| held |= fact == tuple);
        held
    };
    for at in 0..records.size as i32 {
        if records.kind_of(at) != kind("dependency") {
            continue;
        }
        for &subject in records.list(at, slot("dependency", "subject")) {
            let (of, field, predicate) = match records.kind_of(subject) {
                of if of == kind("package") => ("package", "id", PACKAGE),
                _ => ("member", "key", MODULE),
            };
            let node = bridged.node(at).expect("a node");
            let word = document
                .words()
                .find(text(subject, of, field))
                .expect("a word");
            if !holds(document.define(predicate), &[node, word]) {
                return Some(format!("dependency {at} is not node {node}"));
            }
        }
    }
    for at in 0..records.size as i32 {
        if records.kind_of(at) != kind("dependencyGroup") {
            continue;
        }
        for &direct in records.list(at, slot("dependencyGroup", "direct")) {
            let nodes = [at, direct].map(|at| bridged.node(at).expect("a node"));
            if !holds(document.define(DIRECT), &nodes) {
                return Some(format!("group {at} is not node {}", nodes[0]));
            }
        }
    }
    let rooted = (0..records.size as i32)
        .filter(|&at| records.kind_of(at) == kind("producer"))
        .flat_map(|producer| {
            let workspaces = records.list(producer, slot("producer", "workspaces"));
            workspaces
                .iter()
                .map(move |&workspace| (producer, workspace))
        })
        .filter(|&(_, workspace)| {
            !records
                .list(workspace, slot("workspace", "root"))
                .is_empty()
        });
    for (producer, workspace) in rooted {
        let Some(&(graph, local)) = bridged.workspaces.get(&(producer, workspace)) else {
            return Some(format!("workspace {workspace} of {producer} has no place"));
        };
        for &root in records.list(workspace, slot("workspace", "root")) {
            let word = document
                .words()
                .find(text(root, "member", "key"))
                .expect("a word");
            let roots = document.graph(graph as usize).relation(ROOT);
            if !roots.is_some_and(|roots| holds(roots, &[local, word])) {
                return Some(format!(
                    "workspace {workspace} of {producer} is not {graph}/{local}"
                ));
            }
        }
    }
    None
}

fn refused(refusal: Refusal) -> String {
    match refusal {
        Refusal::Overlay(error) => error.message(),
        Refusal::Budget { budget, limit } => format!("{} {limit}", budget.name()),
        Refusal::Fail(Fail::Error(message)) => message,
        Refusal::Fail(fail) => format!("{fail:?}"),
    }
}

fn lines(path: &str) -> Vec<Json> {
    corpus_source(path)
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("a case is JSON"))
        .collect()
}

#[test]
fn bridges_the_corpus_as_its_macrographs_state() {
    #[derive(serde::Deserialize)]
    struct Raw {
        name: String,
        document: Box<serde_json::value::RawValue>,
    }
    let validate: HashMap<String, String> = corpus_source("format/validate.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let raw: Raw = serde_json::from_str(line).expect("a case is JSON");
            (raw.name, raw.document.get().to_string())
        })
        .collect();
    let mut failed = Vec::new();
    let (mut run, mut compared) = (0, 0);
    for case in lines("format/overlays.jsonl") {
        if case["expected"].get("overlays").is_none() {
            continue;
        }
        let document = match case["micrograph"].as_str() {
            Some(name) => corpus_source(&format!("format/micrographs/{name}.json")),
            None => validate[texts(&case["validate"])].clone(),
        };
        let registry = corpus_registry(texts(&case["registry"]));
        compared += check(texts(&case["name"]), &document, &registry, &mut failed);
        run += 1;
    }
    let registry = corpus_registry("micro-sbom");
    let mut documents: Vec<PathBuf> = fs::read_dir(corpus().join("documents"))
        .expect("documents")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    documents.sort();
    for path in documents {
        let document = fs::read_to_string(&path).expect("a document");
        let json: Json = serde_json::from_str(&document).expect("JSON");
        if json["spec"] != "micro-sbom" {
            continue;
        }
        compared += check(
            &path.display().to_string(),
            &document,
            &registry,
            &mut failed,
        );
        run += 1;
    }
    assert!(run > 30, "only {run} documents");
    assert!(compared > 0, "no overlay compared through an engine's");
    assert!(
        failed.is_empty(),
        "{} of {run} differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn listings_differ_by_one_fact_or_one_flag() {
    let spec = spec();
    let registry = corpus_registry("micro-sbom");
    let document = corpus_source("documents/flagged-example.json");
    let mut opened = opened(&spec, &document, &registry);
    let whole = listed_whole(&spec, &mut opened);
    let mut less = listed_whole(&spec, &mut opened);
    less.define.pop();
    assert!(differs(&less, &whole).is_some());
    let flag = less.predicate("unresolved").expect("a predicate");
    let mut unflagged = listed_whole(&spec, &mut opened);
    let before = unflagged.define.len();
    unflagged.define.retain(|(predicate, _)| *predicate != flag);
    assert!(unflagged.define.len() < before, "the document flags a node");
    assert!(differs(&unflagged, &whole).is_some());
    let mut fewer = listed_whole(&spec, &mut opened);
    fewer.graphs.iter_mut().for_each(|(_, facts)| {
        facts.pop();
    });
    assert!(differs(&fewer, &whole).is_some());
    let document = corpus_source("documents/modules-1.json");
    let mut valued = self::opened(&spec, &document, &registry);
    let whole = listed_whole(&spec, &mut valued);
    let mut changed = listed_whole(&spec, &mut valued);
    let value = changed
        .graphs
        .iter_mut()
        .flat_map(|(_, facts)| facts.iter_mut())
        .flat_map(|(_, items)| items.iter_mut())
        .find_map(|item| match item {
            Item::Value(value) => Some(value),
            _ => None,
        })
        .expect("the document states a value");
    value.push_str(" changed");
    assert!(differs(&changed, &whole).is_some());
}

fn on_node(listing: &mut Listing) -> Option<&mut BNode> {
    let facts = listing.graphs.iter_mut().flat_map(|(_, facts)| facts);
    facts
        .flat_map(|(_, items)| items)
        .find_map(|item| match item {
            Item::Node(node) => Some(node),
            _ => None,
        })
}

#[test]
fn listings_differ_by_a_fact_on_another_node_or_workspace() {
    let spec = spec();
    let registry = corpus_registry("micro-sbom");
    let document = corpus_source("documents/flagged-example.json");
    let mut opened = opened(&spec, &document, &registry);
    let whole = listed_whole(&spec, &mut opened);
    let nodes: HashSet<BNode> = whole
        .define
        .iter()
        .flat_map(|(_, items)| items)
        .filter_map(|item| match item {
            Item::Node(node) => Some(*node),
            _ => None,
        })
        .collect();
    let mut probe = listed_whole(&spec, &mut opened);
    let node = *on_node(&mut probe).expect("a graph fact names a node");
    for other in nodes.iter().filter(|&&other| other != node) {
        let mut moved = listed_whole(&spec, &mut opened);
        *on_node(&mut moved).expect("a node") = *other;
        assert!(differs(&moved, &whole).is_some(), "{other:?} for {node:?}");
    }
    let document = corpus_source("documents/workspaces-2.json");
    let mut opened = self::opened(&spec, &document, &registry);
    let whole = listed_whole(&spec, &mut opened);
    let mut moved = listed_whole(&spec, &mut opened);
    let (workspaces, facts) = moved
        .graphs
        .iter_mut()
        .find(|(workspaces, _)| *workspaces > 1)
        .expect("a graph of several workspaces");
    let workspace = facts
        .iter_mut()
        .flat_map(|(_, items)| items)
        .find_map(|item| match item {
            Item::Workspace(workspace) => Some(workspace),
            _ => None,
        })
        .expect("a fact names a workspace");
    *workspace = (*workspace + 1) % *workspaces;
    assert!(differs(&moved, &whole).is_some());
}

struct Stating {
    name: &'static str,
    subject: &'static str,
    // None states a built-in.
    value_type: Option<Json>,
    path: Vec<i32>,
    values: Vec<Json>,
}

impl Overlaid for Stating {
    fn stated(&self) -> Done<Vec<Stated>> {
        Ok(vec![Stated {
            name: self.name.to_string(),
            subject: self.subject.to_string(),
            declared: self
                .value_type
                .clone()
                .map(|value_type| (value_type, Vec::<Arc<Named>>::new())),
        }])
    }

    fn each_value(
        &mut self,
        _: usize,
        visit: &mut dyn FnMut(&[i32], &Json) -> Done<()>,
    ) -> crate::overlay::error::Read<()> {
        for value in &self.values {
            visit(&self.path, value)?;
        }
        Ok(())
    }
}

fn stating(stating: &mut Stating) -> Result<Listing, String> {
    stating_in(&corpus_source("documents/flagged-example.json"), stating)
}

// Positions -1 and -2 are the first producer and its first workspace, -3
// the last producer's first workspace.
fn stating_in(document: &str, stating: &mut Stating) -> Result<Listing, String> {
    let spec = spec();
    let registry = corpus_registry("micro-sbom");
    let opened = opened(&spec, document, &registry);
    let producer = spec.kind_named("producer").expect("a kind") as i32;
    let producers: Vec<i32> = (0..opened.records.size as i32)
        .filter(|&at| opened.records.kind_of(at) == producer)
        .collect();
    let workspaces = spec.kinds[producer as usize]
        .role("workspaces")
        .expect("a slot");
    let first = |at: i32| opened.records.list(at, workspaces)[0];
    for position in &mut stating.path {
        *position = match *position {
            -1 => producers[0],
            -2 => first(producers[0]),
            -3 => first(producers[producers.len() - 1]),
            position => position,
        };
    }
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let built = state(&spec, &opened.records, stating, &mut builder, &mut work);
    let mut listing = Listing::new(&built_ins());
    match state(&spec, &opened.records, stating, &mut listing, &mut work) {
        Ok(_) => match built {
            Ok(_) => Ok(listing),
            Err(refusal) => Err(format!("The builder refuses: {}", refused(refusal))),
        },
        Err(refusal) => Err(refused(refusal)),
    }
}

#[test]
fn a_path_to_no_record_is_refused() {
    let refusal = stating(&mut Stating {
        name: "example.stated",
        subject: "member",
        value_type: Some(serde_json::json!({"type": "string"})),
        path: vec![-1, -2, i32::MAX],
        values: vec![Json::String("a".to_string())],
    })
    .err()
    .expect("a path to no record is refused");
    assert!(
        refusal.starts_with("Overlay example.stated: Record 2147483647 is no member"),
        "{refusal}"
    );
}

fn binary64(value: f64) -> Json {
    Json::Number(serde_json::Number::from_f64(value).expect("a finite number"))
}

#[test]
fn whole_binary64_naturals_bridge_exactly() {
    let listing = stating(&mut Stating {
        name: "example.stated",
        subject: "producer",
        value_type: Some(serde_json::json!({"type": "natural"})),
        path: vec![-1],
        values: [2f64.powi(60), 2f64.powi(70), 1e21, 1e38, 2f64.powi(127)]
            .map(binary64)
            .to_vec(),
    })
    .expect("naturals bridge");
    let stated: BTreeSet<&str> = listing
        .graphs
        .iter()
        .flat_map(|(_, facts)| facts)
        .flat_map(|(_, items)| items)
        .filter_map(|item| match item {
            Item::Value(value) => Some(value.as_str()),
            _ => None,
        })
        .collect();
    let exact = BTreeSet::from([
        "1152921504606846976",
        "1180591620717411303424",
        "1000000000000000000000",
        "99999999999999997748809823456034029568",
        "170141183460469231731687303715884105728",
    ]);
    assert_eq!(stated, exact);
}

#[test]
fn naturals_from_2_to_the_128_are_refused() {
    for value in [2f64.powi(128), 1e40, 1e300] {
        let refusal = stating(&mut Stating {
            name: "example.stated",
            subject: "producer",
            value_type: Some(serde_json::json!({"type": "natural"})),
            path: vec![-1],
            values: vec![binary64(value)],
        })
        .err()
        .expect("no natural holds it");
        assert!(refusal.contains("No natural holds"), "{refusal}");
    }
}

fn stated_values(value_type: Json, values: Vec<Json>) -> Result<BTreeSet<String>, String> {
    let listing = stating(&mut Stating {
        name: "example.stated",
        subject: "producer",
        value_type: Some(value_type),
        path: vec![-1],
        values,
    })?;
    Ok(listing
        .graphs
        .iter()
        .flat_map(|(_, facts)| facts)
        .flat_map(|(_, items)| items)
        .filter_map(|item| match item {
            Item::Value(value) => Some(value.clone()),
            _ => None,
        })
        .collect())
}

#[test]
fn naturals_within_values_bridge_exactly() {
    let [big, bigger] = [2f64.powi(60), 2f64.powi(100)].map(binary64);
    let cases = [
        (
            serde_json::json!({"type": "list", "items": {"type": "natural"}}),
            Json::Array(vec![big.clone(), bigger.clone(), Json::from(7)]),
            "[1152921504606846976,1267650600228229401496703205376,7]",
        ),
        (
            serde_json::json!({"type": "map", "values": {"type": "natural"}}),
            serde_json::json!({"a": bigger, "b": 1e21}),
            r#"{"a":1267650600228229401496703205376,"b":1000000000000000000000}"#,
        ),
        (
            serde_json::json!({"type": "object", "properties": {"at": {"type": "natural"}, "as": {"type": "json"}}, "required": []}),
            serde_json::json!({"at": big, "as": big}),
            r#"{"as":1152921504606846976,"at":1152921504606846976}"#,
        ),
        (
            serde_json::json!({"type": "union", "alternatives": {"n": {"type": "natural"}, "z": {"type": "null"}}}),
            bigger.clone(),
            "1267650600228229401496703205376",
        ),
        (
            serde_json::json!({"type": "list", "items": {"type": "union", "alternatives": {"l": {"type": "list", "items": {"type": "natural"}}, "z": {"type": "null"}}}}),
            serde_json::json!([null, [bigger]]),
            "[null,[1267650600228229401496703205376]]",
        ),
        (
            serde_json::json!({"type": "union", "alternatives": {"a": {"type": "json"}, "n": {"type": "natural"}}}),
            big.clone(),
            "1152921504606846976",
        ),
        (
            serde_json::json!({"type": "union", "alternatives": {"a": {"type": "list", "items": {"type": "json"}}, "b": {"type": "list", "items": {"type": "natural"}}}}),
            serde_json::json!([big, 1e40]),
            "[1152921504606846976,1e+40]",
        ),
    ];
    for (value_type, value, exact) in cases {
        let stated = stated_values(value_type, vec![value]).expect("naturals bridge");
        assert_eq!(stated, BTreeSet::from([exact.to_string()]));
    }
    let json = stated_values(
        serde_json::json!({"type": "json"}),
        vec![
            binary64(2f64.powi(60)),
            serde_json::json!({"a": [binary64(-(2f64.powi(60))), 1e21, 0.5, 7]}),
        ],
    )
    .expect("json values bridge");
    assert_eq!(
        json,
        BTreeSet::from([
            "1152921504606846976".to_string(),
            r#"{"a":[-1152921504606846976,1e+21,0.5,7]}"#.to_string(),
        ])
    );
    let refusal = stated_values(
        serde_json::json!({"type": "list", "items": {"type": "natural"}}),
        vec![Json::Array(vec![binary64(2f64.powi(128))])],
    )
    .expect_err("no natural holds it");
    assert!(
        refusal.starts_with("The builder refuses: Overlay example.stated: ")
            && refusal.contains("does not take"),
        "{refusal}"
    );
}

#[test]
fn structure_the_model_has_no_place_for_is_refused() {
    let refusal = |spec: &str| match super::Kinds::of(&Spec::compile(spec).expect("a spec")) {
        Err(Fail::Error(message)) => message,
        _ => panic!("refused"),
    };
    assert_eq!(
        refusal(&corpus_source("specs/micro-sbom-extended.json")),
        "The fact model has no place for producer's services"
    );
    let spec = corpus_source("specs/micro-sbom.json");
    let package = r#""host": true
        }
      ],
      "slots": [],
      "keys": {
        "id": "i"
      }"#;
    let noted = spec.replace(
        package,
        r#""host": true
        },
        {"name": "note", "type": "string", "optional": true}
      ],
      "slots": [],
      "keys": {
        "id": "i",
        "note": "x"
      }"#,
    );
    assert_ne!(noted, spec);
    assert_eq!(
        refusal(&noted),
        "The fact model has no place for package's note"
    );
    let serviced = spec.replace(
        &format!("{package}\n    }}\n  ],\n  \"blocks\": ["),
        &format!(
            r#"{package}
    }},
    {{"name": "service", "identity": [{{"name": "name", "type": "string"}}], "slots": [], "keys": {{"name": "n"}}}}
  ],
  "blocks": [
    {{"kind": "service", "key": "s"}},"#
        ),
    );
    assert_ne!(serviced, spec);
    assert_eq!(
        refusal(&serviced),
        "The fact model has no place for kind service"
    );
    assert!(super::Kinds::of(&self::spec()).is_ok());
}

#[test]
fn paths_no_subject_has_are_refused() {
    let flagged = corpus_source("documents/flagged-example.json");
    let two = flagged
        .replace(
            r#"{"m":[2,0,1],"r":2}"#,
            r#"{"m":[2,0,1],"r":2},
    {"m":[2,0,1],"r":0}"#,
        )
        .replace(
            r#"{"s":"pom.xml","t":"maven","w":[0]}"#,
            r#"{"s":"pom.xml","t":"maven","w":[0]},
    {"s":"b.xml","t":"maven","w":[1]}"#,
        );
    assert_ne!(two, flagged);
    let cases: [(&str, Vec<i32>, &str); 4] = [
        (
            &flagged,
            vec![-1, -2],
            "A path of 2 positions is no subject here",
        ),
        (&flagged, vec![-2, -2, 0], "is no producer"),
        (&two, vec![-1, -3, 0], "is no workspace of"),
        (&flagged, vec![-1, -2, -1], "is no member"),
    ];
    for (document, path, problem) in cases {
        let refusal = stating_in(
            document,
            &mut Stating {
                name: "example.stated",
                subject: "member",
                value_type: Some(serde_json::json!({"type": "string"})),
                path,
                values: vec![Json::String("a".to_string())],
            },
        )
        .err()
        .expect("a refusal");
        assert!(
            refusal.starts_with("Overlay example.stated: ") && refusal.contains(problem),
            "{refusal}"
        );
    }
}

#[test]
fn an_undeclared_overlay_that_is_no_built_in_is_refused() {
    let refusal = stating(&mut Stating {
        name: "example.stated",
        subject: "producer",
        value_type: None,
        path: vec![-1],
        values: vec![Json::String("a".to_string())],
    })
    .err()
    .expect("a refusal");
    assert_eq!(
        refusal,
        "Overlay example.stated: The fact model has no built-in example.stated"
    );
}

#[test]
fn a_value_its_type_refuses_names_the_overlay() {
    let refusal = stating(&mut Stating {
        name: "example.stated",
        subject: "producer",
        value_type: Some(serde_json::json!({"type": "string"})),
        path: vec![-1],
        values: vec![Json::from(1)],
    })
    .err()
    .expect("a refusal");
    assert!(
        refusal.starts_with("The builder refuses: Overlay example.stated: "),
        "{refusal}"
    );
}

struct Unlaid;

impl Overlaid for Unlaid {
    fn stated(&self) -> Done<Vec<Stated>> {
        Ok(Vec::new())
    }

    fn each_value(
        &mut self,
        _: usize,
        _: &mut dyn FnMut(&[i32], &Json) -> Done<()>,
    ) -> crate::overlay::error::Read<()> {
        Ok(())
    }
}

#[test]
fn workspaces_and_members_no_producer_reaches_are_refused() {
    let spec = spec();
    let flagged = corpus_source("documents/flagged-example.json");
    let cases = [
        (
            flagged.replace(
                r#"{"m":[2,0,1],"r":2}"#,
                r#"{"m":[2,0,1],"r":2},
    {"m":[1],"r":1}"#,
            ),
            "No producer's graph has workspace",
        ),
        (
            flagged.replace(
                r#"{"k":"org.example:parent"}"#,
                r#"{"k":"org.example:parent"},
    {"k":"org.example:c"}"#,
            ),
            "No producer's graph has member",
        ),
    ];
    for (document, problem) in cases {
        assert_ne!(document, flagged);
        let records = Records::parse(&spec, document.as_bytes()).expect("records");
        let refusal = listing_of(&spec, &records, &mut Unlaid)
            .err()
            .expect("a refusal");
        assert!(refusal.starts_with(problem), "{refusal}");
    }
}

#[test]
fn a_bridge_past_its_budget_is_refused_as_such() {
    let spec = spec();
    let registry = corpus_registry("micro-sbom");
    let mut opened = opened(
        &spec,
        &corpus_source("documents/flagged-example.json"),
        &registry,
    );
    for budget in 1.. {
        let meter = Meter {
            budget: f64::from(budget),
            time_limit_ms: f64::INFINITY,
            memory_limit: f64::INFINITY,
            asked: Instant::now(),
        };
        let mut work = Work::new("bridge", &meter);
        match bridge(&spec, &opened.records, &mut opened.loaded, &mut work) {
            Ok(_) => break,
            Err(Refusal::Fail(Fail::Budget { .. })) => {}
            Err(refusal) => panic!("{budget}: {}", refused(refusal)),
        }
    }
}

#[test]
fn an_overlay_named_as_a_renamed_built_in_is_refused() {
    for name in ["declaredAt", "generatedBy"] {
        let refusal = stating(&mut Stating {
            name,
            subject: "producer",
            value_type: Some(serde_json::json!({"type": "string"})),
            path: vec![-1],
            values: vec![Json::String("a".to_string())],
        })
        .err()
        .expect("a refusal");
        assert!(
            refusal.contains("is a built-in predicate's name"),
            "{refusal}"
        );
    }
}
