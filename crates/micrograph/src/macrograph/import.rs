use std::cell::Cell;
use std::io::{self, BufReader};
use std::ops::Range;
use std::rc::Rc;

use serde_json::value::RawValue;

use crate::build::Builder;
use crate::graph::unknown::{Unknown, UnknownParts};
use crate::macrograph::digest::Digest;
use crate::macrograph::given::{
    Dependency, DependencyValues, Element, Field, Flag, Given, Index, Listed, Member, Package, Raw,
    Root, Values, Workspace, given,
};
use crate::macrograph::read::{At, Kept, Reader, Reading, Refused, SomeValues, record};
use crate::overlay::error::OverlayError;
use crate::overlay::json::write_string;
use crate::overlay::ordered::canonical_object;
use crate::overlay::registry::Declaration;
use crate::overlay::trees::TreeMeter;
use crate::overlay::write::held::Held;
use crate::spec::Spec;
use crate::store::{Numbering, Store};
use crate::util::i_json::{Breaks, Utf8, text_refused};
use crate::util::interner::{Interner, Symbol};
use crate::util::js::{compare_code_units, number};
use crate::util::seeded::HashMap;
use crate::work::Fail;

/// A macrograph read into a store and its values: the micrograph they write,
/// and the parts its reader skipped.
pub struct Imported {
    pub document: String,
    pub skipped: UnknownParts,
}

/// A document's text: a micrograph, kept whole if asked, or a macrograph as given.
pub enum DocumentText {
    Micrograph(Option<Vec<u8>>),
    Macrograph(Box<Given>),
}

/// Reads the text `input` gives, refusing what I-JSON or JSON refuses unless it
/// is a micrograph (§3), and what is neither encoding. Holds a piece of the text
/// at a time and, if `keep`, all of it until its object names an encoding.
pub fn document_text(input: impl io::Read, keep: bool) -> Reading<DocumentText> {
    let encoding = Rc::new(Cell::new(false));
    let mut scanned = Scanned {
        input,
        utf8: Utf8::default(),
        breaks: Breaks::default(),
        kept: keep.then(Vec::new),
        encoding: encoding.clone(),
    };
    let given = given(BufReader::with_capacity(1 << 16, &mut scanned), encoding);
    io::copy(&mut scanned, &mut io::sink())
        .map_err(|problem| Fail::Error(format!("The text cannot be read: {problem}")))?;
    let Scanned {
        utf8, breaks, kept, ..
    } = scanned;
    if !utf8.finish() {
        return Err(text_refused("is not UTF-8").into());
    }
    if let Ok(given) = &given
        && given.object
        && matches!(given.root.encoding, Field::Missing)
    {
        return Ok(DocumentText::Micrograph(kept.map(|kept| kept.concat())));
    }
    drop(kept);
    breaks.finish().map_err(text_refused)?;
    let given = given.map_err(|problem| {
        if problem.is_data() {
            Fail::Error(format!("The macrograph cannot be read: {problem}"))
        } else {
            text_refused(format!("is no JSON: {problem}"))
        }
    })?;
    match given.root.encoding {
        Field::Given(encoding) if given.object && given.texts.resolve(encoding) == "macrograph" => {
            Ok(DocumentText::Macrograph(Box::new(given)))
        }
        _ => Err(Refused::Macrograph {
            rule: "encoding",
            message: "The text is neither a micrograph nor a macrograph".into(),
        }),
    }
}

// The text as it is read, checked as it passes, and kept until it names an encoding.
struct Scanned<R> {
    input: R,
    utf8: Utf8,
    breaks: Breaks,
    kept: Option<Vec<Vec<u8>>>,
    encoding: Rc<Cell<bool>>,
}

impl<R: io::Read> io::Read for Scanned<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.input.read(into)?;
        let piece = &into[..read];
        self.utf8.feed(piece);
        self.breaks.feed(piece);
        if self.encoding.get() {
            self.kept = None;
        } else if let Some(kept) = &mut self.kept {
            kept.push(piece.to_vec());
        }
        Ok(read)
    }
}

/// Reads the macrograph `given` into the empty `store` and `held`, refusing a
/// part it does not know unless `drop_unknown` (E8), and one other than its
/// graph and values write (§3a), found with at most `tree_limit` dependency reads,
/// which it counts in `tree_reads` whether or not it refuses.
pub fn import(
    given: Given,
    store: &mut Store,
    held: &mut Held,
    drop_unknown: bool,
    tree_limit: f64,
    tree_reads: &mut f64,
) -> Reading<Imported> {
    let spec = store.shared_spec().clone();
    let subjects: Vec<String> = spec
        .subjects
        .iter()
        .map(|subject| subject.name.clone())
        .collect();
    let mut reader = Reader::new(&given, held, &subjects, &spec.rules.unknown)?;
    reader.check(&spec.name, spec.version)?;
    if !drop_unknown && let Some(refused) = reader.skipped.refusal(&spec.rules.unknown) {
        return Err(refused.into());
    }
    let mut graph = Graph::new(&spec, &given.texts)?;
    graph.root(&mut reader, &given.root)?;
    let batch = std::mem::take(&mut graph.batch);
    let nodes = store.commit(&batch.rows()?, &batch.text())?;
    drop(batch);
    let numbering = store.numbering(store.size())?;
    graph.set(&mut reader, store, &nodes, &numbering)?;
    drop(graph);
    let merged = reader
        .skipped
        .parts()
        .iter()
        .any(|part| matches!(part, Unknown::Member { .. }));
    if !merged {
        let mut digest = Digest::default();
        Canonical {
            reader: &mut reader,
            digest: &mut digest,
        }
        .root(&given.root, &spec)?;
        let given_digest = digest.finish();
        let (mut written, reads) =
            reader
                .held
                .macrograph(store, TreeMeter::new(tree_limit), None)?;
        *tree_reads = reads;
        if written.digest(reader.held, None)? != given_digest {
            return Err(Refused::Macrograph {
                rule: "notCanonical",
                message: "The macrograph is not the one its graph writes".into(),
            });
        }
    }
    let skipped = std::mem::take(&mut reader.skipped);
    drop(reader);
    drop(given);
    let document = held.document(store)?;
    Ok(Imported { document, skipped })
}

fn o3(name: &str, detail: &str) -> Refused {
    OverlayError::new("O3", name, detail).into()
}

// The elements of a list the reader accepted.
fn elements<T>(listed: &Listed<T>) -> impl Iterator<Item = &T> {
    let all: &[Element<T>] = match listed {
        Field::Given(all) => all,
        _ => &[],
    };
    all.iter().filter_map(|element| match element {
        Element::Given(given) => Some(given),
        Element::Wrong => None,
    })
}

fn symbol(field: &Field<Symbol>) -> Option<Symbol> {
    field.given().copied()
}

fn position(index: Index) -> usize {
    index
        .position()
        .expect("the reader refuses what is no index") as usize
}

fn accepted<T>(element: &Option<Element<T>>) -> Option<&T> {
    match element {
        Some(Element::Given(given)) => Some(given),
        _ => None,
    }
}

// A builder input's member: a flag or its targets; absent where not given.
enum Input<'i> {
    True,
    Refs(&'i [i32]),
}

// Builder inputs by ref, `!at` for reserved input `at`, each defined once in any order.
#[derive(Default)]
struct Batch {
    rows: Vec<i32>,
    text: Vec<u16>,
    // Each ref's rows and text, once defined.
    defined: Vec<Option<(Range<usize>, Range<usize>)>>,
}

impl Batch {
    fn reserve(&mut self) -> i32 {
        self.defined.push(None);
        !(self.defined.len() as i32 - 1)
    }

    fn define(
        &mut self,
        at: i32,
        kind: &crate::spec::Kind,
        strings: &[(&str, &str)],
        members: &[(&str, Input)],
    ) {
        let index = !at as usize;
        let (row, unit) = (self.rows.len(), self.text.len());
        self.rows.push(kind.index as i32);
        for field in &kind.strings {
            match strings.iter().find(|(name, _)| *name == field.name) {
                Some((_, text)) => {
                    let start = self.text.len();
                    self.text.extend(text.encode_utf16());
                    self.rows.push((self.text.len() - start) as i32);
                }
                None => self.rows.push(Builder::ABSENT),
            }
        }
        for name in &kind.input_members {
            match members.iter().find(|(member, _)| member == name) {
                Some((_, Input::True)) => self.rows.push(Builder::TRUE),
                Some((_, Input::Refs(targets))) => {
                    self.rows.push(targets.len() as i32);
                    self.rows.extend_from_slice(targets);
                }
                None => self.rows.push(Builder::ABSENT),
            }
        }
        self.defined[index] = Some((row..self.rows.len(), unit..self.text.len()));
    }

    fn add(
        &mut self,
        kind: &crate::spec::Kind,
        strings: &[(&str, &str)],
        members: &[(&str, Input)],
    ) -> i32 {
        let at = self.reserve();
        self.define(at, kind, strings, members);
        at
    }

    // The rows by ref, as the builder numbers them.
    fn rows(&self) -> Reading<Vec<i32>> {
        let mut rows = Vec::with_capacity(self.rows.len());
        for (at, defined) in self.defined.iter().enumerate() {
            let Some((range, _)) = defined else {
                return Err(Fail::Error(format!("Ref {} is not defined", !(at as i32))).into());
            };
            rows.extend_from_slice(&self.rows[range.clone()]);
        }
        Ok(rows)
    }

    fn text(&self) -> Vec<u16> {
        let mut text = Vec::with_capacity(self.text.len());
        for (_, range) in self.defined.iter().flatten() {
            text.extend_from_slice(&self.text[range.clone()]);
        }
        text
    }
}

struct Kinds<'s> {
    producer: &'s crate::spec::Kind,
    workspace: &'s crate::spec::Kind,
    member: &'s crate::spec::Kind,
    dependency: &'s crate::spec::Kind,
    group: &'s crate::spec::Kind,
    replacement: &'s crate::spec::Kind,
    package: &'s crate::spec::Kind,
}

// A value of an overlay for the subject its refs name, as the macrograph gives it.
struct Valued<'a> {
    owner: u32,
    // Where its subject's refs start in `Graph::paths`, and how many.
    path: u32,
    width: u8,
    claims: bool,
    value: Raw<'a>,
}

// The graph a macrograph gives, as builder inputs in the order its reader
// reserves them, and the values it gives the graph's subjects.
struct Graph<'s, 'a> {
    texts: &'s Interner,
    kinds: Kinds<'s>,
    batch: Batch,
    packages: HashMap<Symbol, i32>,
    paths: Vec<i32>,
    values: Vec<Valued<'a>>,
}

impl<'s, 'a> Graph<'s, 'a> {
    fn new(spec: &'s Spec, texts: &'s Interner) -> Reading<Self> {
        let kind = |name: &str| {
            spec.kind_named(name)
                .map(|at| &spec.kinds[at])
                .ok_or_else(|| Fail::Error(format!("The spec has no kind {name}")))
        };
        Ok(Graph {
            texts,
            kinds: Kinds {
                producer: kind("producer")?,
                workspace: kind("workspace")?,
                member: kind("member")?,
                dependency: kind("dependency")?,
                group: kind("dependencyGroup")?,
                replacement: kind("replacement")?,
                package: kind("package")?,
            },
            batch: Batch::default(),
            packages: HashMap::default(),
            paths: Vec::new(),
            values: Vec::new(),
        })
    }

    fn text(&self, symbol: Symbol) -> &'s str {
        self.texts.resolve(symbol)
    }

    fn root(&mut self, reader: &mut Reader<'s, 'a>, root: &'s Root) -> Reading<()> {
        for producer in elements(&root.producers) {
            let at = self.batch.reserve();
            let mut workspaces = Vec::new();
            for workspace in elements(&producer.workspaces) {
                workspaces.push(self.workspace(reader, at, workspace)?);
            }
            let mut strings = Vec::new();
            for (name, field) in [
                ("tool", &producer.tool),
                ("source", &producer.source),
                ("run", &producer.run),
            ] {
                if let Some(text) = symbol(field) {
                    strings.push((name, self.text(text)));
                }
            }
            self.batch.define(
                at,
                self.kinds.producer,
                &strings,
                &[("workspaces", Input::Refs(&workspaces))],
            );
            self.valued(reader, &[at], &producer.values, "producer")?;
        }
        for entry in elements(&root.packages) {
            let kept = reader.values(&entry.values, &At::ROOT, "package")?;
            if kept.is_empty() {
                continue;
            }
            let id = accepted(&entry.package)
                .and_then(|package| symbol(&package.id))
                .expect("the reader refuses a package with no id");
            let Some(&node) = self.packages.get(&id) else {
                return Err(Refused::Macrograph {
                    rule: "unknownPackage",
                    message: format!(
                        "The macrograph has values of package {}, which it has not",
                        self.text(id)
                    ),
                });
            };
            self.keep(&[node], kept);
        }
        Ok(())
    }

    fn package(&mut self, id: Symbol) -> i32 {
        if let Some(&found) = self.packages.get(&id) {
            return found;
        }
        let text = self.text(id);
        let added = self.batch.add(self.kinds.package, &[("id", text)], &[]);
        self.packages.insert(id, added);
        added
    }

    fn valued(
        &mut self,
        reader: &mut Reader<'s, 'a>,
        path: &[i32],
        values: &Values,
        kind: &str,
    ) -> Reading<()> {
        let kept = reader.values(values, &At::ROOT, kind)?;
        self.keep(path, kept);
        Ok(())
    }

    fn keep(&mut self, path: &[i32], kept: SomeValues<'a>) {
        if kept.is_empty() {
            return;
        }
        let start = u32::try_from(self.paths.len()).expect("a macrograph's subjects fit");
        self.paths.extend_from_slice(path);
        for (claims, listed) in [(false, kept.overlays), (true, kept.claims)] {
            for Kept { owner, value, .. } in listed {
                self.values.push(Valued {
                    owner: owner as u32,
                    path: start,
                    width: path.len() as u8,
                    claims,
                    value,
                });
            }
        }
    }

    fn workspace(
        &mut self,
        reader: &mut Reader<'s, 'a>,
        producer: i32,
        workspace: &'s Workspace,
    ) -> Reading<i32> {
        let at = self.batch.reserve();
        let members: Vec<&Member> = elements(&workspace.members).collect();
        let member_refs: Vec<i32> = members.iter().map(|_| self.batch.reserve()).collect();
        let mut keys: HashMap<Symbol, i32> = HashMap::default();
        for (member, &ref_) in members.iter().zip(&member_refs) {
            let key = symbol(&member.key).expect("the reader refuses a member with no key");
            if keys.insert(key, ref_).is_some() {
                return Err(record(
                    "W3c",
                    format!("W3c: a workspace has two members {}", self.text(key)),
                ));
            }
        }
        let keyed = |graph: &Self, key: Symbol, rule: &str| {
            keys.get(&key).copied().ok_or_else(|| {
                record(
                    rule,
                    format!("{rule}: a workspace has no member {}", graph.text(key)),
                )
            })
        };
        let dependencies: Vec<&Dependency> = elements(&workspace.dependencies).collect();
        let dependency_refs: Vec<i32> = dependencies.iter().map(|_| self.batch.reserve()).collect();
        let at_index = |index: Index| dependency_refs[position(index)];
        let refs = |listed: &Field<Vec<Index>>| {
            listed.given().map(|listed| {
                listed
                    .iter()
                    .map(|&index| at_index(index))
                    .collect::<Vec<i32>>()
            })
        };
        for (dependency, &ref_) in dependencies.iter().zip(&dependency_refs) {
            let depends_on = refs(&dependency.depends_on);
            let mut members = Vec::new();
            if let Some(depends_on) = &depends_on {
                members.push(("dependsOn", Input::Refs(depends_on)));
            }
            match symbol(&dependency.member) {
                Some(member) => {
                    let target = [keyed(self, member, "W3b")?];
                    members.push(("member", Input::Refs(&target)));
                    self.batch
                        .define(ref_, self.kinds.dependency, &[], &members);
                }
                None => {
                    let given = accepted(&dependency.package)
                        .expect("the reader refuses a dependency of neither");
                    let id = symbol(&given.id).expect("the reader refuses a package with no id");
                    let target = [self.package(id)];
                    members.push(("package", Input::Refs(&target)));
                    if dependency.unresolved == Flag::True {
                        members.push(("unresolved", Input::True));
                        if dependency.incomplete == Flag::True {
                            members.push(("incomplete", Input::True));
                        }
                    }
                    self.batch
                        .define(ref_, self.kinds.dependency, &[], &members);
                    self.valued(
                        reader,
                        &[producer, target[0]],
                        &given.values,
                        "producerPackage",
                    )?;
                }
            }
        }
        for (member, &ref_) in members.iter().zip(&member_refs) {
            let path = [producer, at, ref_];
            let mut groups = Vec::new();
            for group in elements(&member.groups) {
                let direct = refs(&group.direct);
                let replacements: Option<Vec<i32>> = match &group.replacements {
                    Field::Given(_) => Some(
                        elements(&group.replacements)
                            .map(|pair| {
                                let (from, to) = ([at_index(pair.from)], [at_index(pair.to)]);
                                self.batch.add(
                                    self.kinds.replacement,
                                    &[],
                                    &[("from", Input::Refs(&from)), ("to", Input::Refs(&to))],
                                )
                            })
                            .collect(),
                    ),
                    _ => None,
                };
                let mut inputs = Vec::new();
                if group.unresolved == Flag::True {
                    inputs.push(("unresolved", Input::True));
                    if group.incomplete == Flag::True {
                        inputs.push(("incomplete", Input::True));
                    }
                }
                if let Some(direct) = &direct {
                    inputs.push(("direct", Input::Refs(direct)));
                }
                if let Some(replacements) = &replacements {
                    inputs.push(("replacements", Input::Refs(replacements)));
                }
                let name = symbol(&group.name).expect("the reader refuses a group with no name");
                let name = self.text(name);
                let added = self.batch.add(self.kinds.group, &[("name", name)], &inputs);
                self.valued(reader, &[producer, at, ref_, added], &group.values, "group")?;
                for use_ in elements(&group.uses) {
                    let path = [producer, at, ref_, added, at_index(use_.dependency)];
                    self.valued(reader, &path, &use_.values, "use")?;
                }
                groups.push(added);
            }
            let given = accepted(&member.package);
            let node =
                given.map(|given| {
                    [self.package(
                        symbol(&given.id).expect("the reader refuses a package with no id"),
                    )]
                });
            let mut inputs = Vec::new();
            if let Some(node) = &node {
                inputs.push(("package", Input::Refs(node)));
            }
            if !groups.is_empty() {
                inputs.push(("dependencyGroups", Input::Refs(&groups)));
            }
            let key = symbol(&member.key).expect("the reader refuses a member with no key");
            let key = self.text(key);
            self.batch
                .define(ref_, self.kinds.member, &[("key", key)], &inputs);
            if let (Some(given), Some([node])) = (given, node) {
                self.valued(reader, &[producer, node], &given.values, "producerPackage")?;
            }
            self.valued(reader, &path, &member.values, "member")?;
            for entry in elements(&member.dependencies) {
                let path = [producer, at, ref_, at_index(entry.dependency)];
                self.valued(reader, &path, &entry.values, "memberDependency")?;
            }
        }
        let unreached = refs(&workspace.unreached);
        let root = symbol(&workspace.root).expect("the reader refuses a workspace with no root");
        let root = [keyed(self, root, "W3")?];
        let mut inputs = vec![
            ("root", Input::Refs(&root)),
            ("members", Input::Refs(&member_refs)),
        ];
        if let Some(unreached) = &unreached {
            inputs.push(("unreached", Input::Refs(unreached)));
        }
        self.batch.define(at, self.kinds.workspace, &[], &inputs);
        self.valued(reader, &[producer, at], &workspace.values, "workspace")?;
        Ok(at)
    }

    // Sets the values on the nodes the batch's refs are, each element of a
    // list of values checked against its type.
    fn set(
        &self,
        reader: &mut Reader,
        store: &Store,
        nodes: &[i32],
        numbering: &Numbering,
    ) -> Reading<()> {
        let held = &mut *reader.held;
        let mut path = Vec::new();
        for valued in &self.values {
            path.clear();
            let start = valued.path as usize;
            for &at in &self.paths[start..start + valued.width as usize] {
                let node = nodes[!at as usize];
                if numbering.position(node).is_none() {
                    return Err(Fail::Error(format!("Node {node} is not numbered")).into());
                }
                path.push(node);
            }
            let overlay = valued.owner as usize;
            let owner = &held.owners().all()[overlay];
            let name = owner.name.clone();
            let Declaration::Overlay { repeatable, .. } = owner.spec else {
                unreachable!("the reader keeps only overlays' values");
            };
            if valued.claims && repeatable {
                return Err(o3(&name, "is repeatable, but has claims"));
            }
            let listed;
            let each: &[Raw] = if repeatable || valued.claims {
                match serde_json::from_str::<Vec<&RawValue>>(valued.value) {
                    Ok(given) if !given.is_empty() => {
                        listed = given.into_iter().map(RawValue::get).collect::<Vec<_>>();
                        &listed
                    }
                    _ => {
                        let what = if valued.claims {
                            "has claims"
                        } else {
                            "is repeatable, but a value is"
                        };
                        return Err(o3(&name, &format!("{what} no list of values")));
                    }
                }
            } else {
                std::slice::from_ref(&valued.value)
            };
            for one in each {
                let value = held.value(one)?;
                let id = held
                    .pool()
                    .id(value)
                    .expect("the pool holds the value it read");
                if !held.owners().all()[overlay]
                    .spec
                    .value()
                    .accepts(held.pool(), id)
                {
                    return Err(o3(&name, "has a value its spec refuses"));
                }
                if valued.claims {
                    held.set_at(store, overlay, &path, one, true)?;
                } else {
                    held.set_value(store, overlay, &path, value)?;
                }
            }
        }
        Ok(())
    }
}

// The canonical JSON (§6) of the macrograph its reader reads, overlays it
// skips and entries left with no values dropped, as its graph's would be.
struct Canonical<'c, 'r, 'a> {
    reader: &'c mut Reader<'r, 'a>,
    digest: &'c mut Digest,
}

impl<'a> Canonical<'_, '_, 'a> {
    fn push(&mut self, text: &str) {
        self.digest.out().push_str(text);
    }

    fn string(&mut self, text: &str) {
        write_string(text, self.digest.out());
    }

    fn symbol(&mut self, symbol: Symbol) {
        let text = self.reader.given.texts.resolve(symbol);
        write_string(text, self.digest.out());
    }

    fn key(&mut self, first: &mut bool, name: &str) {
        if !std::mem::take(first) {
            self.push(",");
        }
        self.string(name);
        self.push(":");
    }

    fn number(&mut self, value: f64) {
        self.push(&number(value));
    }

    fn index(&mut self, index: Index) {
        self.push(itoa::Buffer::new().format(position(index)));
    }

    fn list<T>(
        &mut self,
        listed: impl Iterator<Item = T>,
        mut each: impl FnMut(&mut Self, T) -> Reading<()>,
    ) -> Reading<()> {
        self.push("[");
        for (at, element) in listed.enumerate() {
            if at > 0 {
                self.push(",");
            }
            each(self, element)?;
        }
        self.push("]");
        Ok(())
    }

    fn indices(&mut self, listed: &[Index]) -> Reading<()> {
        self.list(listed.iter(), |canonical, &index| {
            canonical.index(index);
            Ok(())
        })
    }

    fn root(&mut self, root: &Root, spec: &Spec) -> Reading<()> {
        let mut first = true;
        self.push("{");
        if !self.reader.declarations.is_empty() {
            self.key(&mut first, "declarations");
            self.declarations()?;
        }
        self.key(&mut first, "encoding");
        self.string("macrograph");
        let packages = self.entries(&root.packages, |entry| &entry.values, "package")?;
        if !packages.is_empty() {
            self.key(&mut first, "packages");
            self.list(packages.into_iter(), |canonical, (entry, kept)| {
                let id = accepted(&entry.package)
                    .and_then(|package| symbol(&package.id))
                    .expect("the reader refuses a package with no id");
                let mut first = true;
                canonical.push("{");
                canonical.values_of(&mut first, &kept, true)?;
                canonical.values_of(&mut first, &kept, false)?;
                canonical.key(&mut first, "package");
                canonical.push("{");
                canonical.key(&mut true, "id");
                canonical.symbol(id);
                canonical.push("}}");
                Ok(())
            })?;
        }
        self.key(&mut first, "producers");
        self.list(elements(&root.producers), |canonical, producer| {
            canonical.producer(producer)
        })?;
        self.key(&mut first, "spec");
        self.string(&spec.name);
        self.key(&mut first, "version");
        self.number(spec.version);
        self.push("}");
        Ok(())
    }

    fn declarations(&mut self) -> Reading<()> {
        let count = self.reader.declarations.len();
        self.list(0..count, |canonical, at| {
            let members = canonical.reader.declarations[at].members(canonical.reader.given)?;
            canonical.push(&canonical_object(&members.known));
            Ok(())
        })
    }

    // The entries of a list of values left with values, and those values.
    fn entries<'g, T>(
        &mut self,
        listed: &'g Listed<T>,
        values: impl Fn(&T) -> &Values,
        kind: &str,
    ) -> Reading<Vec<(&'g T, SomeValues<'a>)>> {
        let mut kept = Vec::new();
        for entry in elements(listed) {
            let values = self.reader.values(values(entry), &At::ROOT, kind)?;
            if !values.is_empty() {
                kept.push((entry, values));
            }
        }
        Ok(kept)
    }

    fn producer(&mut self, producer: &crate::macrograph::given::Producer) -> Reading<()> {
        let kept = self
            .reader
            .values(&producer.values, &At::ROOT, "producer")?;
        let mut first = true;
        self.push("{");
        self.values_of(&mut first, &kept, true)?;
        self.values_of(&mut first, &kept, false)?;
        if let Some(run) = symbol(&producer.run) {
            self.key(&mut first, "run");
            self.symbol(run);
        }
        if let Some(source) = symbol(&producer.source) {
            self.key(&mut first, "source");
            self.symbol(source);
        }
        self.key(&mut first, "tool");
        self.symbol(symbol(&producer.tool).expect("the reader refuses a producer with no tool"));
        self.key(&mut first, "workspaces");
        self.list(elements(&producer.workspaces), |canonical, workspace| {
            canonical.workspace(workspace)
        })?;
        self.push("}");
        Ok(())
    }

    fn workspace(&mut self, workspace: &Workspace) -> Reading<()> {
        let kept = self
            .reader
            .values(&workspace.values, &At::ROOT, "workspace")?;
        let mut first = true;
        self.push("{");
        self.values_of(&mut first, &kept, true)?;
        if matches!(workspace.dependencies, Field::Given(_)) {
            self.key(&mut first, "dependencies");
            self.list(
                elements(&workspace.dependencies),
                |canonical, dependency| canonical.dependency(dependency),
            )?;
        }
        self.key(&mut first, "members");
        self.list(elements(&workspace.members), |canonical, member| {
            canonical.member(member)
        })?;
        self.values_of(&mut first, &kept, false)?;
        self.key(&mut first, "root");
        self.symbol(symbol(&workspace.root).expect("the reader refuses a workspace with no root"));
        if let Some(unreached) = workspace.unreached.given() {
            self.key(&mut first, "unreached");
            self.indices(unreached)?;
        }
        self.push("}");
        Ok(())
    }

    fn dependency(&mut self, dependency: &Dependency) -> Reading<()> {
        let mut first = true;
        self.push("{");
        if let Some(depends_on) = dependency.depends_on.given() {
            self.key(&mut first, "dependsOn");
            self.indices(depends_on)?;
        }
        match symbol(&dependency.member) {
            Some(member) => {
                self.key(&mut first, "member");
                self.symbol(member);
            }
            None => {
                let unresolved = dependency.unresolved == Flag::True;
                if unresolved && dependency.incomplete == Flag::True {
                    self.key(&mut first, "incomplete");
                    self.push("true");
                }
                self.key(&mut first, "package");
                self.package(
                    accepted(&dependency.package)
                        .expect("the reader refuses a dependency of neither"),
                )?;
                if unresolved {
                    self.key(&mut first, "unresolved");
                    self.push("true");
                }
            }
        }
        self.push("}");
        Ok(())
    }

    fn package(&mut self, package: &Package) -> Reading<()> {
        let kept = self
            .reader
            .values(&package.values, &At::ROOT, "producerPackage")?;
        let mut first = true;
        self.push("{");
        self.values_of(&mut first, &kept, true)?;
        self.key(&mut first, "id");
        self.symbol(symbol(&package.id).expect("the reader refuses a package with no id"));
        self.values_of(&mut first, &kept, false)?;
        self.push("}");
        Ok(())
    }

    fn member(&mut self, member: &Member) -> Reading<()> {
        let kept = self.reader.values(&member.values, &At::ROOT, "member")?;
        let mut first = true;
        self.push("{");
        self.values_of(&mut first, &kept, true)?;
        let dependencies = self.entries(
            &member.dependencies,
            |entry| &entry.values,
            "memberDependency",
        )?;
        self.dependency_values(&mut first, "dependencies", dependencies)?;
        if matches!(member.groups, Field::Given(_)) {
            self.key(&mut first, "dependencyGroups");
            self.list(elements(&member.groups), |canonical, group| {
                canonical.group(group)
            })?;
        }
        self.key(&mut first, "key");
        self.symbol(symbol(&member.key).expect("the reader refuses a member with no key"));
        self.values_of(&mut first, &kept, false)?;
        if let Some(given) = accepted(&member.package) {
            self.key(&mut first, "package");
            self.package(given)?;
        }
        self.push("}");
        Ok(())
    }

    fn group(&mut self, group: &crate::macrograph::given::Group) -> Reading<()> {
        let kept = self.reader.values(&group.values, &At::ROOT, "group")?;
        let unresolved = group.unresolved == Flag::True;
        let mut first = true;
        self.push("{");
        self.values_of(&mut first, &kept, true)?;
        if let Some(direct) = group.direct.given() {
            self.key(&mut first, "direct");
            self.indices(direct)?;
        }
        if unresolved && group.incomplete == Flag::True {
            self.key(&mut first, "incomplete");
            self.push("true");
        }
        self.key(&mut first, "name");
        self.symbol(symbol(&group.name).expect("the reader refuses a group with no name"));
        self.values_of(&mut first, &kept, false)?;
        if matches!(group.replacements, Field::Given(_)) {
            self.key(&mut first, "replacements");
            self.list(elements(&group.replacements), |canonical, pair| {
                canonical.push("{");
                canonical.key(&mut true, "from");
                canonical.index(pair.from);
                canonical.push(",");
                canonical.string("to");
                canonical.push(":");
                canonical.index(pair.to);
                canonical.push("}");
                Ok(())
            })?;
        }
        if unresolved {
            self.key(&mut first, "unresolved");
            self.push("true");
        }
        let uses = self.entries(&group.uses, |entry| &entry.values, "use")?;
        self.dependency_values(&mut first, "uses", uses)?;
        self.push("}");
        Ok(())
    }

    fn dependency_values(
        &mut self,
        first: &mut bool,
        name: &str,
        kept: Vec<(&DependencyValues, SomeValues<'a>)>,
    ) -> Reading<()> {
        if kept.is_empty() {
            return Ok(());
        }
        self.key(first, name);
        self.list(kept.into_iter(), |canonical, (entry, kept)| {
            let mut first = true;
            canonical.push("{");
            canonical.values_of(&mut first, &kept, true)?;
            canonical.key(&mut first, "dependency");
            canonical.index(entry.dependency);
            canonical.values_of(&mut first, &kept, false)?;
            canonical.push("}");
            Ok(())
        })
    }

    fn values_of(&mut self, first: &mut bool, kept: &SomeValues<'a>, claims: bool) -> Reading<()> {
        let (name, listed) = if claims {
            ("claims", &kept.claims)
        } else {
            ("overlays", &kept.overlays)
        };
        if listed.is_empty() {
            return Ok(());
        }
        self.key(first, name);
        self.overlays(listed, claims)
    }

    // Kept values by the names given, a namespace's by its members' names.
    fn overlays(&mut self, kept: &[Kept<'a>], claims: bool) -> Reading<()> {
        let mut named: Vec<(&str, Range<usize>)> = Vec::new();
        for (at, each) in kept.iter().enumerate() {
            match named.last_mut() {
                Some((_, range))
                    if each.member.is_some() && kept[range.start].name == each.name =>
                {
                    range.end = at + 1
                }
                _ => named.push((self.reader.given.texts.resolve(each.name), at..at + 1)),
            }
        }
        named.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
        self.push("{");
        for (at, (name, range)) in named.into_iter().enumerate() {
            if at > 0 {
                self.push(",");
            }
            self.string(name);
            self.push(":");
            let members = &kept[range];
            if members[0].member.is_none() {
                self.value(&members[0], claims)?;
                continue;
            }
            let mut order: Vec<&Kept> = members.iter().collect();
            order.sort_by(|x, y| {
                compare_code_units(
                    x.member.as_deref().unwrap_or(""),
                    y.member.as_deref().unwrap_or(""),
                )
            });
            self.push("{");
            for (at, each) in order.into_iter().enumerate() {
                if at > 0 {
                    self.push(",");
                }
                self.string(each.member.as_deref().unwrap_or(""));
                self.push(":");
                self.value(each, claims)?;
            }
            self.push("}");
        }
        self.push("}");
        Ok(())
    }

    fn value(&mut self, kept: &Kept<'a>, claims: bool) -> Reading<()> {
        let repeatable = matches!(
            self.reader.held.owners().all()[kept.owner].spec,
            Declaration::Overlay {
                repeatable: true,
                ..
            }
        );
        if !(claims || repeatable) {
            return self.pooled(kept.value);
        }
        let listed: Vec<&RawValue> = serde_json::from_str(kept.value)
            .map_err(|problem| Fail::Error(format!("A list of values is no list: {problem}")))?;
        self.list(listed.into_iter(), |canonical, one| {
            canonical.pooled(one.get())
        })
    }

    // A value as its pool writes it, the same as a writer's of the same value.
    fn pooled(&mut self, value: Raw<'a>) -> Reading<()> {
        let held = &mut *self.reader.held;
        let index = held.value(value)?;
        let id = held
            .pool()
            .id(index)
            .expect("the pool holds the value it read");
        held.pool().write(id, self.digest.out());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{DocumentText, document_text};
    use crate::macrograph::read::Refused;
    use crate::overlay::error::Refusal;
    use crate::work::Fail;

    #[test]
    fn tells_the_encodings_apart() {
        for (text, micrograph) in [
            (r#"{"spec":"micro-sbom","version":1}"#, true),
            ("{}", true),
            (r#"{"a":[{"encoding":1}],"encoding":"macrograph"}"#, false),
        ] {
            let read = document_text(text.as_bytes(), true);
            match read {
                Ok(DocumentText::Micrograph(kept)) => {
                    assert!(micrograph, "{text}");
                    assert_eq!(kept.as_deref(), Some(text.as_bytes()));
                }
                Ok(DocumentText::Macrograph(_)) => assert!(!micrograph, "{text}"),
                Err(_) => panic!("{text}"),
            }
        }
        for text in [
            r#"{"encoding":"micrograph"}"#,
            r#"{"encoding":null}"#,
            r#"{"encoding":["macrograph"]}"#,
            r#"[{"encoding":"macrograph"}]"#,
            r#""macrograph""#,
            "null",
        ] {
            assert!(
                matches!(
                    document_text(text.as_bytes(), false),
                    Err(Refused::Macrograph {
                        rule: "encoding",
                        ..
                    })
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn refuses_no_json_and_macrographs_no_i_json() {
        for text in [
            "",
            "{",
            "{} {}",
            r#"{"encoding":"macrograph","encoding":"macrograph"}"#,
            r#"{"encoding":"macrograph","encoding":1}"#,
            r#"{"encoding":1,"encoding":"macrograph"}"#,
            &format!(
                r#"{{"encoding":"macrograph","a":{}{}}}"#,
                "[".repeat(64),
                "]".repeat(64)
            ),
            "{\"encoding\":\"macrograph\",\"a\":\"\\ud800\"}",
        ] {
            assert!(
                matches!(
                    document_text(text.as_bytes(), false),
                    Err(Refused::Read(Refusal::Fail(Fail::Text(message))))
                        if message.starts_with("Document text: ")
                ),
                "{text}"
            );
        }
    }
}
