mod declare;
mod json;
#[cfg(test)]
mod tests;
mod workspace;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::cache::Ledger;
use crate::facts::predicates::{DECLARED_AT, RUN, SOURCE, TOOL};
use crate::facts::{
    Builder, Document, Place, Predicate, PredicateId, Sort, Term, column_json, fits, omitted,
};
use crate::memory::{Drawn, Memory};
use crate::overlay::ordered::Json;
use crate::overlay::types::{Type, Unwritten, ValueType, same_type};
use crate::util::bytes::{HeapBytes, shared_bytes};
use crate::util::i_json::i_json_text;
use crate::work::{Done, Fail, Meter, Work, error};

use workspace::Parsed;
pub use workspace::{Statements, WorkspaceInput};

/// What a statement names, by the shape of its subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Shape {
    /// A producer, or a workspace in a workspace's statements.
    Whole = 0,
    /// A package, or a member in a workspace's statements.
    One = 1,
    Group = 2,
    GroupDependency = 3,
    MemberDependency = 4,
    /// `b` terms from `a` in the statements' terms.
    Terms = 5,
}

impl Shape {
    pub(crate) fn of(number: u32) -> Done<Shape> {
        Ok(match number {
            0 => Shape::Whole,
            1 => Shape::One,
            2 => Shape::Group,
            3 => Shape::GroupDependency,
            4 => Shape::MemberDependency,
            5 => Shape::Terms,
            _ => return error(format!("No subject shape {number}")),
        })
    }
}

/// A statement row: predicate, shape, two subject numbers, and how many
/// values it takes, the next in order.
pub const STATEMENT_WIDTH: usize = 5;

/// A term of a `Terms` subject: its tag and two numbers.
pub const TERM_WIDTH: usize = 3;

/// What a term of a `Terms` subject names, by its numbers `a` and `b`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Tag {
    Word = 0,
    Workspace = 1,
    Group = 2,
    /// The dependency group `a` reads entry `b` as.
    GroupDependency = 3,
    /// Each dependency member `a` reads entry `b` as.
    MemberDependency = 4,
}

impl Tag {
    pub(crate) fn of(number: u32) -> Done<Tag> {
        Ok(match number {
            0 => Tag::Word,
            1 => Tag::Workspace,
            2 => Tag::Group,
            3 => Tag::GroupDependency,
            4 => Tag::MemberDependency,
            _ => return error(format!("No term tag {number}")),
        })
    }

    fn sort(self) -> Sort {
        match self {
            Tag::Word => Sort::Word,
            Tag::Workspace => Sort::Workspace,
            Tag::Group => Sort::Group,
            Tag::MemberDependency | Tag::GroupDependency => Sort::Dependency,
        }
    }
}

/// A builder several producers write into at once: each workspace is encoded
/// apart, and only its facts take the builder.
pub struct Writer {
    held: Mutex<Held>,
    memory: Arc<Memory>,
    // Set under `held`; read without it, so a producer is refused at once.
    interrupted: AtomicBool,
    /// Taken only briefly, so a producer is numbered while workspaces write.
    producers: Mutex<Vec<Producer>>,
    signatures: Vec<Signature>,
    unwritten: Vec<PredicateId>,
}

/// Its graph is made at the next write.
struct Producer {
    texts: [Vec<String>; 3],
    _drawn: Drawn,
}

impl Producer {
    fn name(&self, graph: u32) -> String {
        match self.texts[0].first() {
            Some(tool) => format!("Producer {graph} ({tool})"),
            None => format!("Producer {graph}"),
        }
    }
}

/// What a statement of a predicate must be.
pub(crate) struct Signature {
    name: Box<str>,
    graph: bool,
    built_in: bool,
    terms: Box<[Sort]>,
    values: Box<[Arc<ValueType>]>,
    omitted: Option<usize>,
}

impl Signature {
    fn of(predicate: &Predicate) -> Signature {
        Signature {
            name: predicate.name.clone(),
            graph: predicate.place == Place::Graph,
            built_in: predicate.built_in,
            terms: predicate
                .columns
                .iter()
                .filter(|sort| !matches!(sort, Sort::Value(_)))
                .cloned()
                .collect(),
            values: predicate
                .columns
                .iter()
                .filter_map(|sort| match sort {
                    Sort::Value(value_type) => Some(value_type.clone()),
                    _ => None,
                })
                .collect(),
            omitted: omitted(&predicate.columns).map(|(column, _)| column),
        }
    }

    /// Whether a statement of `shape` stands for each dependency its group reaches.
    pub(crate) fn covers(&self, shape: Shape) -> bool {
        shape == Shape::Group && self.terms.len() == 4 && self.omitted == Some(3)
    }

    pub(crate) fn values(&self) -> u32 {
        self.values.len() as u32
    }
}

/// A document, drawn from `memory` while held, and the predicates its text
/// leaves out.
pub struct Built {
    pub document: Arc<Document>,
    pub unwritten: Vec<Predicate>,
    memory: Arc<Memory>,
    _unwritten_drawn: Drawn,
}

pub(crate) struct Held {
    pub builder: Builder,
    pub graphs: u32,
    drawn: Drawn,
    graph_bytes: Vec<usize>,
    graphs_bytes: usize,
}

impl Held {
    /// Draws what the builder holds once graph `touched` and any new graph
    /// changed, past the limit if need be: the input it took was drawn.
    fn settle(&mut self, touched: Option<u32>) {
        let new = self.graph_bytes.len() as u32..self.graphs;
        for at in touched.into_iter().chain(new) {
            let bytes = self.builder.graph_heap_bytes(at);
            match self.graph_bytes.get_mut(at as usize) {
                Some(was) => {
                    self.graphs_bytes = self.graphs_bytes - *was + bytes;
                    *was = bytes;
                }
                None => {
                    self.graph_bytes.push(bytes);
                    self.graphs_bytes += bytes;
                }
            }
        }
        let bytes = self.builder.shared_heap_bytes()
            + self.graphs_bytes
            + self.graph_bytes.capacity() * size_of::<usize>();
        self.drawn.settle(bytes);
    }
}

const BUILDING: &str = "The fact builder";

/// A step that draws what its tickets count from `memory`, with no budget of its own.
fn drawing(operator: &str, memory: &Arc<Memory>) -> Work {
    Work::of(
        operator,
        &Meter {
            budget: f64::INFINITY,
            time_limit_ms: f64::INFINITY,
            memory_limit: f64::INFINITY,
            asked: Instant::now(),
        },
        Ledger::new(f64::INFINITY, memory.clone()),
    )
}

impl Writer {
    /// Declares the JSON text `declarations` (see `declare`); gives each
    /// predicate's id in their order.
    pub fn new(declarations: &str, memory: Arc<Memory>) -> Done<(Writer, Vec<PredicateId>)> {
        let _text = memory.draw(BUILDING, declarations.len())?;
        let text = i_json_text(declarations.as_bytes())
            .map_err(|problem| Fail::Text(format!("Declarations text: {problem}")))?;
        let declarations: serde_json::Value = serde_json::from_str(text)
            .or_else(|problem| error(format!("Declarations are no JSON: {problem}")))?;
        let mut builder = Builder::new(&mut drawing(BUILDING, &memory));
        let (ids, unwritten) = declare::declare(&mut builder, &declarations)?;
        let signatures = builder.predicates().iter().map(Signature::of).collect();
        let mut held = Held {
            builder,
            graphs: 0,
            drawn: memory.none(),
            graph_bytes: Vec::new(),
            graphs_bytes: 0,
        };
        held.drawn
            .resize(BUILDING, held.builder.shared_heap_bytes())?;
        Ok((
            Writer {
                held: Mutex::new(held),
                memory,
                interrupted: AtomicBool::new(false),
                producers: Mutex::default(),
                signatures,
                unwritten,
            },
            ids,
        ))
    }

    /// Runs `write` on the builder, once `graph` is a producer's; a write
    /// that fails may have stated part of its facts, so the writer then
    /// refuses further use.
    pub(crate) fn writing<T>(
        &self,
        graph: Option<u32>,
        write: impl FnOnce(&mut Held) -> Done<T>,
    ) -> Done<T> {
        let mut held = self.held.lock().or_else(|_| interrupted())?;
        if self.interrupted.load(Ordering::Relaxed) {
            return interrupted();
        }
        if let Err(fail) = self.made(&mut held) {
            self.interrupted.store(true, Ordering::Relaxed);
            held.settle(None);
            return Err(fail);
        }
        if let Some(graph) = graph.filter(|&graph| graph >= held.graphs) {
            held.settle(None);
            return error(format!("No producer {graph}"));
        }
        let written = write(&mut held);
        if written.is_err() {
            self.interrupted.store(true, Ordering::Relaxed);
        }
        held.settle(graph);
        written
    }

    /// Makes the graphs of producers numbered since the last write, in number order.
    fn made(&self, held: &mut Held) -> Done<()> {
        let producers = self.producers.lock().or_else(|_| interrupted())?;
        let Held {
            builder, graphs, ..
        } = held;
        for producer in &producers[*graphs as usize..] {
            let words = [TOOL, SOURCE, RUN]
                .into_iter()
                .zip(&producer.texts)
                .flat_map(|(predicate, texts)| texts.iter().map(move |text| (predicate, text)))
                .map(|(predicate, text)| Ok((predicate, builder.word(text)?)))
                .collect::<Done<Vec<_>>>()?;
            let mut graph = builder.graph();
            debug_assert_eq!(graph.at(), *graphs, "a producer's graph is its number");
            for (predicate, word) in words {
                graph.state(predicate, &[Term::Word(word)])?;
            }
            *graphs += 1;
        }
        Ok(())
    }

    fn producer_name(&self, graph: u32) -> String {
        match self.producers.lock() {
            Ok(producers) => match producers.get(graph as usize) {
                Some(producer) => producer.name(graph),
                None => format!("Producer {graph}"),
            },
            Err(_) => format!("Producer {graph}"),
        }
    }

    pub(crate) fn signature(&self, predicate: PredicateId) -> Done<&Signature> {
        match self.signatures.get(predicate as usize) {
            Some(signature) => Ok(signature),
            None => error(format!("No predicate {predicate}")),
        }
    }

    /// Refuses what the builder would refuse of `statements`, so a call
    /// that fails states nothing; a refusal of a row names its subject as
    /// `named` gives it. `subjects` bounds a row's subject numbers, `term`
    /// each term of a `Terms` subject. Gives each row's first value.
    pub(crate) fn check(
        &self,
        statements: &Statements,
        values: &Parsed,
        in_workspace: bool,
        subjects: impl Fn(Shape, u32, u32) -> Done<()>,
        term: impl Fn(Tag, u32, u32) -> Done<()>,
        named: impl Fn(&[u32; STATEMENT_WIDTH]) -> String,
    ) -> Done<Vec<u32>> {
        use Sort::{Dependency, Group, Word, Workspace};
        if !statements.rows.len().is_multiple_of(STATEMENT_WIDTH) {
            return error(format!(
                "Statement rows hold {STATEMENT_WIDTH} numbers each"
            ));
        }
        let mut sorts: Vec<Sort> = Vec::new();
        let mut starts = Vec::with_capacity(statements.rows.len() / STATEMENT_WIDTH);
        let mut next = 0;
        let mut one = |row: &[u32; STATEMENT_WIDTH]| -> Done<()> {
            let signature = self.signature(row[0])?;
            let name = &signature.name;
            if !signature.graph {
                return error(format!("{name} is no graph's predicate"));
            }
            let shape = Shape::of(row[1])?;
            let subject: &[Sort] = match (in_workspace, shape) {
                (_, Shape::Terms) if row[0] == DECLARED_AT => {
                    return error(format!("{name} is stated of member.dependency(entry)"));
                }
                (_, Shape::Terms) if signature.built_in => {
                    return error(format!("{name} is stated of its own subject, not of terms"));
                }
                (_, Shape::Terms) => {
                    sorts.clear();
                    for &[tag, a, b] in statements.terms(row[2], row[3])? {
                        let tag = Tag::of(tag)?;
                        term(tag, a, b)?;
                        sorts.push(tag.sort());
                    }
                    &sorts
                }
                (false, Shape::Whole) => &[],
                (false, Shape::One) => &[Word],
                (true, Shape::Whole) => &[Workspace],
                (true, Shape::One) => &[Workspace, Word],
                (true, Shape::Group) => &[Workspace, Word, Group],
                (true, Shape::GroupDependency) => &[Workspace, Word, Group, Dependency],
                (true, Shape::MemberDependency) => &[Workspace, Word, Dependency],
                (false, shape) => return error(format!("A producer's statement has no {shape:?}")),
            };
            subjects(shape, row[2], row[3])?;
            let terms = &signature.terms;
            if !(terms.len() == subject.len() || in_workspace && signature.covers(shape))
                || !terms
                    .iter()
                    .zip(subject)
                    .all(|(sort, given)| sort.holds(given))
            {
                return error(format!("{name} takes no subject ({})", sort_names(subject)));
            }
            if row[4] != signature.values() {
                return error(format!(
                    "{name} takes {} values, not {}",
                    signature.values(),
                    row[4]
                ));
            }
            starts.push(next);
            for value_type in &signature.values {
                let Some(value) = values.get(next) else {
                    return error(format!("{name} takes {} values", signature.values()));
                };
                if !values.values.accepts(value_type, value) {
                    let text = values.values.canonical(value);
                    return error(format!("{name} does not take {text}"));
                }
                if !fits(&values.values, value_type, value) {
                    return error(format!("{name} takes no value nesting past its depth (§8)"));
                }
                next += 1;
            }
            Ok(())
        };
        for row in statements.rows.as_chunks::<STATEMENT_WIDTH>().0 {
            one(row).map_err(|fail| located(fail, || named(row)))?;
        }
        if next as usize != values.len() {
            return error(format!(
                "The statements take {next} values, not {}",
                values.len()
            ));
        }
        Ok(starts)
    }

    /// A producer's graph, with its tool, source and run; numbered at once,
    /// without waiting for a workspace being written.
    pub fn producer(&self, tool: &[String], source: &[String], run: &[String]) -> Done<u32> {
        json::i_json_words(tool.iter().chain(source).chain(run))?;
        if self.interrupted.load(Ordering::Relaxed) {
            return interrupted();
        }
        let texts = [tool.to_vec(), source.to_vec(), run.to_vec()];
        let bytes = size_of::<Producer>() + texts.iter().map(Vec::heap_bytes).sum::<usize>();
        let drawn = self.memory.draw(BUILDING, bytes)?;
        let mut producers = self.producers.lock().or_else(|_| interrupted())?;
        let graph = u32::try_from(producers.len())
            .ok()
            .filter(|&graph| graph < u32::MAX)
            .map_or_else(|| error("A builder holds fewer than 2^32 producers"), Ok)?;
        producers.push(Producer {
            texts,
            _drawn: drawn,
        });
        Ok(graph)
    }

    /// A producer's statements about itself and packages, their words `words`.
    pub fn state(&self, graph: u32, words: &[String], statements: &Statements) -> Done<()> {
        let producer = |fail| located(fail, || self.producer_name(graph));
        let values = statements.parsed().map_err(producer)?;
        json::i_json_words(words.iter()).map_err(producer)?;
        let word = |at: u32| workspace::below(at, words.len(), "word").map(drop);
        let text = |at: u32| match words.get(at as usize) {
            Some(text) => format!("{text:?}"),
            None => format!("word {at}"),
        };
        let starts = self
            .check(
                statements,
                &values,
                false,
                |shape, a, _| match shape {
                    Shape::One => word(a),
                    _ => Ok(()),
                },
                |tag, a, _| match tag {
                    Tag::Word => word(a),
                    _ => error(format!("A producer's statement names no {tag:?}")),
                },
                |row| match Shape::of(row[1]) {
                    Ok(Shape::One) => format!("Package {}", text(row[2])),
                    Ok(Shape::Terms) => match statements.terms(row[2], row[3]) {
                        Ok(terms) => format!(
                            "Terms ({})",
                            terms
                                .iter()
                                .map(|&[tag, a, _]| match Tag::of(tag) {
                                    Ok(Tag::Word) => text(a),
                                    Ok(tag) => format!("{tag:?} {a}"),
                                    Err(_) => "?".into(),
                                })
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        Err(_) => "Terms".into(),
                    },
                    _ => "The producer".into(),
                },
            )
            .map_err(producer)?;
        self.writing(Some(graph), |held| {
            let builder = &mut held.builder;
            let words = words
                .iter()
                .map(|text| builder.word(text))
                .collect::<Done<Vec<_>>>()?;
            let mut graph = builder.graph_at(graph);
            let mut terms = Vec::new();
            for (row, &start) in statements
                .rows
                .as_chunks::<STATEMENT_WIDTH>()
                .0
                .iter()
                .zip(&starts)
            {
                terms.clear();
                match Shape::of(row[1])? {
                    Shape::One => terms.push(Term::Word(words[row[2] as usize])),
                    Shape::Terms => terms.extend(
                        statements
                            .terms(row[2], row[3])?
                            .iter()
                            .map(|&[_, word, _]| Term::Word(words[word as usize])),
                    ),
                    _ => {}
                }
                terms.extend(values.held(start, self.signature(row[0])?.values()));
                graph.state(row[0], &terms)?;
            }
            Ok(())
        })
    }

    /// Encodes `input` in lockfile form apart, then writes its facts and
    /// statements. Gives each statement whose subject names no term, the
    /// others all written.
    pub fn commit(&self, graph: u32, input: WorkspaceInput) -> Done<Vec<String>> {
        workspace::commit(self, graph, input)
    }

    /// The document, drawn while the builder still is, so both count at once.
    pub fn finish(self) -> Done<Built> {
        self.writing(None, |_| Ok(()))?;
        let Held { builder, drawn, .. } = self.held.into_inner().or_else(|_| interrupted())?;
        let document = builder.finish(&mut drawing(BUILDING, &self.memory))?;
        let unwritten = self
            .unwritten
            .iter()
            .map(|&predicate| document.predicates()[predicate as usize].clone())
            .collect();
        let built = Built::of(document, unwritten, self.memory, BUILDING);
        drop(drawn);
        built
    }
}

pub(crate) fn located(fail: Fail, about: impl FnOnce() -> String) -> Fail {
    match fail {
        Fail::Error(message) => Fail::Error(format!("{}: {message}", about())),
        Fail::Type(message) => Fail::Type(format!("{}: {message}", about())),
        fail => fail,
    }
}

fn sort_names(sorts: &[Sort]) -> String {
    sorts
        .iter()
        .map(|sort| match sort {
            Sort::Word => "word",
            Sort::Workspace => "workspace",
            Sort::Group => "group",
            Sort::Dependency => "dependency",
            Sort::Union(_) => "union",
            Sort::Value(_) => "value",
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn interrupted<T>() -> Done<T> {
    error("A failed write left the document incomplete")
}

impl Built {
    fn of(
        document: Document,
        unwritten: Vec<Predicate>,
        memory: Arc<Memory>,
        operator: &str,
    ) -> Done<Built> {
        let unwritten_drawn = memory.draw(operator, unwritten.heap_bytes())?;
        let document = Arc::new(document);
        document
            .share
            .resize(&memory, operator, shared_bytes(&document))?;
        Ok(Built {
            document,
            unwritten,
            memory,
            _unwritten_drawn: unwritten_drawn,
        })
    }

    /// Writes the document canonical without its unwritten predicates' facts,
    /// streamed into `out`.
    pub fn write(&self, out: &mut impl std::io::Write) -> Done<()> {
        let unwritten: Vec<PredicateId> = self
            .document
            .predicates()
            .iter()
            .enumerate()
            .filter(|(_, predicate)| {
                self.unwritten
                    .iter()
                    .any(|left| same_predicate(left, predicate))
            })
            .map(|(at, _)| at as PredicateId)
            .collect();
        self.document
            .write_without(&unwritten, out, &mut drawing("A fact write", &self.memory))
    }

    /// Its host's declarations in the writer's form, `[name, entry]` pairs:
    /// its predicates in order, then the named types they name.
    pub fn declarations(&self) -> Done<String> {
        let mut room = MOST_DECLARED_TYPES;
        let mut pairs = Vec::new();
        let mut named: Vec<(String, Type)> = Vec::new();
        let declared = self.document.predicates().iter();
        for predicate in declared.filter(|predicate| !predicate.built_in) {
            let mut context = Vec::new();
            let mut values = Vec::new();
            for sort in &predicate.columns {
                let (json, names) = match sort {
                    Sort::Value(value) => value
                        .writer_json(&mut room)
                        .or_else(|why| unwritable(why, &predicate.name))?,
                    term => column_json(term).expect("a term sort"),
                };
                match sort {
                    Sort::Value(_) => values.push(json),
                    _ => context.push(json),
                }
                named.extend(names);
            }
            let mut entry = vec![("context".to_string(), Json::Array(context))];
            match <[Json; 1]>::try_from(values) {
                Ok([value]) => entry.push(("value".to_string(), value)),
                Err(values) if values.is_empty() => {}
                Err(values) => entry.push(("values".to_string(), Json::Array(values))),
            }
            if self
                .unwritten
                .iter()
                .any(|left| same_predicate(left, predicate))
            {
                entry.push(("written".to_string(), Json::Bool(false)));
            }
            pairs.push(declaration(&predicate.name, entry));
        }
        let mut types: Vec<(String, Type)> = Vec::new();
        let mut at = 0;
        while let Some((name, named_type)) = named.get(at).cloned() {
            at += 1;
            if let Some((_, known)) = types.iter().find(|(known, _)| *known == name) {
                if same_type(known, &named_type) {
                    continue;
                }
                return error(format!("The document declares two types named {name}"));
            }
            let ValueType::Named { value, .. } = &*named_type else {
                unreachable!("a named type");
            };
            let (json, names) = value
                .writer_json(&mut room)
                .or_else(|why| unwritable(why, &name))?;
            named.extend(names);
            types.push((name.clone(), named_type));
            pairs.push(declaration(&name, vec![("value".to_string(), json)]));
        }
        Ok(Json::Array(pairs).text())
    }
}

// A ref holds its type, so types that name one type twice over write it out
// exponentially often.
const MOST_DECLARED_TYPES: usize = 1 << 16;

fn unwritable<T>(why: Unwritten, name: &str) -> Done<T> {
    match why {
        Unwritten::NoRoom => error(format!(
            "The declarations hold more than {MOST_DECLARED_TYPES} types written out"
        )),
        Unwritten::TwoOfOneName => error(format!("{name} names two types of one name")),
    }
}

fn declaration(name: &str, entry: Vec<(String, Json)>) -> Json {
    Json::Array(vec![Json::String(name.to_string()), Json::Object(entry)])
}

fn same_predicate(x: &Predicate, y: &Predicate) -> bool {
    x.name == y.name
        && x.columns.len() == y.columns.len()
        && x.columns.iter().zip(&y.columns).all(|(x, y)| x.same(y))
}

/// Reads a micrograph's bytes.
pub fn read_document(bytes: &[u8], memory: Arc<Memory>) -> Done<Built> {
    const READING: &str = "A fact read";
    let document = Document::read(bytes, &mut drawing(READING, &memory))?;
    Built::of(document, Vec::new(), memory, READING)
}

/// The union of `documents`, leaving out what any of them leaves out.
pub fn compose_documents(documents: &[&Built], memory: Arc<Memory>) -> Done<Built> {
    const COMPOSING: &str = "A fact composition";
    let parts: Vec<&Document> = documents.iter().map(|built| &*built.document).collect();
    let mut unwritten: Vec<Predicate> = Vec::new();
    for predicate in documents.iter().flat_map(|built| &built.unwritten) {
        if !unwritten
            .iter()
            .any(|known| same_predicate(known, predicate))
        {
            unwritten.push(predicate.clone());
        }
    }
    let document = crate::facts::compose(&parts, &mut drawing(COMPOSING, &memory))?;
    Built::of(document, unwritten, memory, COMPOSING)
}
