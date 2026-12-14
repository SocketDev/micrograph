use std::ops::Range;
use std::sync::Arc;

use crate::facts::codec::Declarations;
use crate::facts::macrograph::{DECLARATION_KEYS, MEMBERS, Nest, WORKSPACES, keys, sort_name};
use crate::facts::model::{Document, Expander, PredicateId, Sort, Stored, Tuples};
use crate::facts::value::Value;
use crate::macrograph::layout::{JsonPart, Layout, Shape, Tree};
use crate::overlay::error::{Read, Refusal};
use crate::overlay::json::write_string;
use crate::overlay::ordered::Json;
use crate::work::{Done, Fail, Work, error};

const FLUSH: usize = 1 << 16;

pub fn write(document: &Document, out: &mut impl std::io::Write, _work: &mut Work) -> Done<()> {
    let mut tree = Writer::new(document)?;
    let mut layout = Layout::new(Part::Root);
    let mut text = String::new();
    let flush = |text: &mut String, out: &mut dyn std::io::Write| -> Done<()> {
        out.write_all(text.as_bytes())
            .or_else(|problem| error(problem.to_string()))?;
        text.clear();
        Ok(())
    };
    while layout.advance(&mut tree, &mut text).map_err(fail)? {
        if text.len() >= FLUSH {
            flush(&mut text, out)?;
        }
    }
    flush(&mut text, out)
}

fn fail(refusal: Refusal) -> Fail {
    match refusal {
        Refusal::Fail(fail) => fail,
        other => unreachable!("a layout refuses only by failing: {other:?}"),
    }
}

#[derive(Clone, Copy)]
enum Rows<'a, 'd> {
    Stated(Tuples<'d>),
    Whole(&'a Stored),
}

impl Rows<'_, '_> {
    fn len(&self) -> usize {
        match self {
            Rows::Stated(tuples) => tuples.len(),
            Rows::Whole(stored) => stored.len,
        }
    }

    fn at(&self, column: usize, row: usize) -> u32 {
        match self {
            Rows::Stated(tuples) => tuples.column(column).get(row),
            Rows::Whole(stored) => stored.columns[column][row],
        }
    }

    fn first(&self, rows: Range<usize>, column: usize, before: impl Fn(u32) -> bool) -> usize {
        let (mut low, end) = (rows.start, rows.end);
        if low == end || !before(self.at(column, low)) {
            return low;
        }
        let mut step = 1;
        while low + step < end && before(self.at(column, low + step)) {
            low += step;
            step *= 2;
        }
        let mut high = (low + step).min(end);
        low += 1;
        while low < high {
            let middle = low + (high - low) / 2;
            if before(self.at(column, middle)) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    fn equal(&self, rows: Range<usize>, column: usize, value: u32) -> Range<usize> {
        let start = self.first(rows.clone(), column, |x| x < value);
        start..self.first(start..rows.end, column, |x| x <= value)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Define,
    Graph(usize),
}

#[derive(Clone)]
enum Name<'d> {
    Text(&'d str),
    Key(PredicateId),
    Word(u32),
    Shared(Arc<str>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Holder {
    Node(Nest, u32),
    Graph(usize),
    Workspace(usize, u32),
    Member(usize, u32, u32),
}

#[derive(Clone)]
enum Part<'d> {
    Root,
    Json(JsonPart),
    Nodes(Nest),
    Facts(Holder),
    Graphs,
    Workspaces(usize),
    Members(usize, u32),
    Entries(Scope, PredicateId, Range<usize>, usize),
    Row(Scope, PredicateId, usize, usize),
    Tagged(&'static Sort, u32),
    Number(u32),
    Word(u32),
    Value(Value<'d>),
}

enum Slot<'d> {
    Unread,
    Absent,
    Stated(Tuples<'d>),
    Whole(Stored),
}

struct Loaded<'d> {
    at: usize,
    slots: Vec<Slot<'d>>,
    members: Option<(u32, Vec<u32>)>,
}

struct Writer<'d> {
    document: &'d Document,
    keys: Vec<String>,
    held: Vec<(Nest, Vec<PredicateId>)>,
    root: Vec<(Name<'d>, Part<'d>)>,
    graph: Option<Loaded<'d>>,
    expander: Expander<'d>,
    /// The layout asks for places in order, so a search resumes where the last began.
    hints: Vec<(usize, [u32; 2])>,
    /// The layout asks for an object's members one at a time.
    object: Option<(Holder, Vec<(Name<'d>, Part<'d>)>)>,
}

impl<'d> Writer<'d> {
    fn new(document: &'d Document) -> Done<Writer<'d>> {
        let declarations = Declarations::of(document, &DECLARATION_KEYS)?;
        let names: Vec<_> = declarations
            .predicates
            .iter()
            .map(|&predicate| {
                (
                    &*document.predicates[predicate as usize].name,
                    Some(predicate),
                )
            })
            .collect();
        let mut order = Vec::new();
        let mut keys_of = vec![String::new(); document.predicates.len()];
        for (key, predicate) in keys(&document.predicates, &names) {
            let predicate = predicate.expect("a declaration written");
            keys_of[predicate as usize] = key;
            order.push(predicate);
        }
        let nests: Vec<Nest> = document.predicates.iter().map(Nest::of).collect();
        let held = [
            Nest::Dependency,
            Nest::Group,
            Nest::Graph,
            Nest::Workspace,
            Nest::Member,
        ]
        .into_iter()
        .map(|nest| {
            let predicates = order
                .iter()
                .copied()
                .filter(|&predicate| nest.holds(nests[predicate as usize]))
                .collect();
            (nest, predicates)
        })
        .collect();
        let text = |text: &'static str| Part::Value(Value::Text(text));
        let mut root = vec![
            (Name::Text("spec"), text("micro-sbom")),
            (Name::Text("encoding"), text("macrograph")),
            (Name::Text("version"), Part::Number(1)),
        ];
        if !declarations.json.is_empty() {
            let json = JsonPart::from(&Json::Array(declarations.json));
            root.push((Name::Text(DECLARATION_KEYS.block), Part::Json(json)));
        }
        if document.dependencies > 0 {
            root.push((Name::Text("dependencies"), Part::Nodes(Nest::Dependency)));
        }
        if document.groups > 0 {
            root.push((Name::Text("groups"), Part::Nodes(Nest::Group)));
        }
        root.push((Name::Text("graphs"), Part::Graphs));
        Ok(Writer {
            document,
            keys: keys_of,
            held,
            root,
            graph: None,
            expander: document.expander(),
            hints: vec![(0, [0, 0]); document.predicates.len()],
            object: None,
        })
    }

    fn loaded(&mut self, at: usize) -> &mut Loaded<'d> {
        if self.graph.as_ref().is_none_or(|graph| graph.at != at) {
            self.graph = Some(Loaded {
                at,
                slots: (0..self.document.predicates.len())
                    .map(|_| Slot::Unread)
                    .collect(),
                members: None,
            });
            self.hints.fill((0, [0, 0]));
        }
        self.graph.as_mut().expect("loaded")
    }

    fn rows(&mut self, scope: Scope, predicate: PredicateId) -> Option<Rows<'_, 'd>> {
        let document = self.document;
        let Scope::Graph(at) = scope else {
            return Some(Rows::Stated(document.define(predicate).stated()));
        };
        if let Slot::Unread = self.loaded(at).slots[predicate as usize] {
            let slot = match document.graph(at).relation(predicate) {
                None => Slot::Absent,
                Some(relation) if relation.covered().is_none() => Slot::Stated(relation.stated()),
                Some(relation) => Slot::Whole(self.expander.whole(relation)),
            };
            self.loaded(at).slots[predicate as usize] = slot;
        }
        match &self.graph.as_ref().expect("loaded").slots[predicate as usize] {
            Slot::Unread | Slot::Absent => None,
            Slot::Stated(tuples) => Some(Rows::Stated(*tuples)),
            Slot::Whole(stored) => Some(Rows::Whole(stored)),
        }
    }

    fn at(&mut self, scope: Scope, predicate: PredicateId, column: usize, row: usize) -> u32 {
        self.rows(scope, predicate)
            .expect("a relation")
            .at(column, row)
    }

    fn placed(&mut self, scope: Scope, predicate: PredicateId, place: &[u32]) -> Range<usize> {
        if let Scope::Graph(at) = scope {
            self.loaded(at);
        }
        let (hint, last) = self.hints[predicate as usize];
        let mut key = [0; 2];
        key[..place.len()].copy_from_slice(place);
        let Some(rows) = self.rows(scope, predicate) else {
            return 0..0;
        };
        let mut found = if key >= last { hint } else { 0 }..rows.len();
        for (column, &value) in place.iter().enumerate() {
            found = rows.equal(found, column, value);
        }
        self.hints[predicate as usize] = (found.start, key);
        found
    }

    fn members(&mut self, at: usize, workspace: u32) -> &[u32] {
        let cached = self
            .loaded(at)
            .members
            .as_ref()
            .is_some_and(|(known, _)| *known == workspace);
        if !cached {
            let mut keys = Vec::new();
            let predicates = self.held_in(Nest::Member).to_vec();
            for predicate in predicates {
                let rows = self.placed(Scope::Graph(at), predicate, &[workspace]);
                for row in rows {
                    let key = self.at(Scope::Graph(at), predicate, 1, row);
                    if keys.last() != Some(&key) {
                        keys.push(key);
                    }
                }
            }
            keys.sort_unstable();
            keys.dedup();
            self.loaded(at).members = Some((workspace, keys));
        }
        &self.loaded(at).members.as_ref().expect("members").1
    }

    fn held_in(&self, nest: Nest) -> &[PredicateId] {
        let (_, predicates) = self
            .held
            .iter()
            .find(|(known, _)| *known == nest)
            .expect("a nest of objects");
        predicates
    }

    fn object(&mut self, holder: Holder) -> &[(Name<'d>, Part<'d>)] {
        if self
            .object
            .as_ref()
            .is_none_or(|(known, _)| *known != holder)
        {
            let object = self.laid_out(holder);
            self.object = Some((holder, object));
        }
        &self.object.as_ref().expect("an object").1
    }

    fn laid_out(&mut self, holder: Holder) -> Vec<(Name<'d>, Part<'d>)> {
        let document = self.document;
        let (scope, nest, place): (Scope, Nest, &[u32]) = match holder {
            Holder::Node(nest, node) => (Scope::Define, nest, &[node]),
            Holder::Graph(at) => (Scope::Graph(at), Nest::Graph, &[]),
            Holder::Workspace(at, workspace) => (Scope::Graph(at), Nest::Workspace, &[workspace]),
            Holder::Member(at, workspace, key) => {
                (Scope::Graph(at), Nest::Member, &[workspace, key])
            }
        };
        let mut object = Vec::new();
        for at in 0..self.held_in(nest).len() {
            let predicate = self.held_in(nest)[at];
            let rows = match holder {
                Holder::Node(nest, node) => {
                    let own = match nest {
                        Nest::Dependency => &Sort::Dependency,
                        _ => &Sort::Group,
                    };
                    let number = match &document.predicates[predicate as usize].columns[0] {
                        Sort::Group => document.dependencies + node,
                        column @ Sort::Union(_) => column
                            .join(own, node)
                            .expect("a node a union column can name"),
                        _ => node,
                    };
                    self.placed(scope, predicate, &[number])
                }
                _ => self.placed(scope, predicate, place),
            };
            if !rows.is_empty() {
                let entries = Part::Entries(scope, predicate, rows, place.len());
                object.push((Name::Key(predicate), entries));
            }
        }
        match holder {
            Holder::Graph(at) if self.document.graph(at).workspaces() > 0 => {
                object.push((Name::Text(WORKSPACES), Part::Workspaces(at)));
            }
            Holder::Workspace(at, workspace) if !self.members(at, workspace).is_empty() => {
                object.push((Name::Text(MEMBERS), Part::Members(at, workspace)));
            }
            _ => {}
        }
        object
    }

    fn term(
        &mut self,
        scope: Scope,
        predicate: PredicateId,
        column: usize,
        row: usize,
    ) -> Part<'d> {
        let document = self.document;
        let number = self.at(scope, predicate, column, row);
        match &document.predicates[predicate as usize].columns[column] {
            Sort::Word => Part::Word(number),
            Sort::Dependency | Sort::Workspace => Part::Number(number),
            Sort::Group => Part::Number(number - document.dependencies),
            Sort::Union(union) => {
                let (sort, number) = union.split(u128::from(number));
                Part::Tagged(sort, number as u32)
            }
            Sort::Value(_) => Part::Value(document.values.get(number)),
        }
    }

    fn width(&self, predicate: PredicateId) -> usize {
        self.document.predicates[predicate as usize].columns.len()
    }
}

fn value_shape(value: &Value) -> Shape {
    match value {
        Value::List(list) => Shape::List(list.len()),
        Value::Object(object) => Shape::Object(object.len()),
        _ => Shape::Scalar,
    }
}

impl<'d> Tree for Writer<'d> {
    type Name = Name<'d>;
    type Part = Part<'d>;

    fn shape(&mut self, part: &Part<'d>, _: bool) -> Read<Shape> {
        Ok(match part {
            Part::Root => Shape::Object(self.root.len()),
            Part::Json(json) => json.shape(),
            Part::Nodes(Nest::Dependency) => Shape::List(self.document.dependencies as usize),
            Part::Nodes(_) => Shape::List(self.document.groups as usize),
            Part::Graphs => Shape::List(self.document.graphs().len()),
            Part::Workspaces(at) => Shape::List(self.document.graph(*at).workspaces() as usize),
            Part::Members(at, workspace) => Shape::Object(self.members(*at, *workspace).len()),
            Part::Facts(holder) => Shape::Object(self.object(*holder).len()),
            Part::Entries(_, predicate, rows, place) => {
                if *place == self.width(*predicate) {
                    Shape::Scalar
                } else {
                    Shape::List(rows.len())
                }
            }
            Part::Row(_, predicate, _, place) => Shape::List(self.width(*predicate) - place),
            Part::Tagged(..) => Shape::Object(1),
            Part::Value(value) => value_shape(value),
            Part::Number(_) | Part::Word(_) => Shape::Scalar,
        })
    }

    fn scalar(&mut self, part: &Part<'d>, out: &mut String) {
        match part {
            Part::Entries(..) => out.push_str("true"),
            Part::Json(json) => json.scalar(out),
            Part::Number(number) => out.push_str(itoa::Buffer::new().format(*number)),
            Part::Word(word) => write_string(self.document.words.get(*word), out),
            Part::Value(Value::Null) => out.push_str("null"),
            Part::Value(Value::Bool(flag)) => out.push_str(if *flag { "true" } else { "false" }),
            Part::Value(Value::Number(text)) => out.push_str(text),
            Part::Value(Value::Text(text)) => write_string(text, out),
            _ => unreachable!("a scalar"),
        }
    }

    fn member(
        &mut self,
        part: &Part<'d>,
        _: bool,
        at: usize,
    ) -> Read<(Option<Name<'d>>, Part<'d>)> {
        Ok(match part {
            Part::Root => {
                let (name, member) = self.root[at].clone();
                (Some(name), member)
            }
            Part::Json(json) => {
                let (name, member) = json.member(true, at);
                (name.map(Name::Shared), Part::Json(member))
            }
            Part::Nodes(nest) => (None, Part::Facts(Holder::Node(*nest, at as u32))),
            Part::Graphs => (None, Part::Facts(Holder::Graph(at))),
            Part::Workspaces(graph) => (None, Part::Facts(Holder::Workspace(*graph, at as u32))),
            Part::Members(graph, workspace) => {
                let key = self.members(*graph, *workspace)[at];
                let member = Part::Facts(Holder::Member(*graph, *workspace, key));
                (Some(Name::Word(key)), member)
            }
            Part::Facts(holder) => {
                let (name, member) = self.object(*holder)[at].clone();
                (Some(name), member)
            }
            Part::Entries(scope, predicate, rows, place) => {
                let row = rows.start + at;
                let member = if self.width(*predicate) - place == 1 {
                    self.term(*scope, *predicate, *place, row)
                } else {
                    Part::Row(*scope, *predicate, row, *place)
                };
                (None, member)
            }
            Part::Row(scope, predicate, row, place) => {
                (None, self.term(*scope, *predicate, place + at, *row))
            }
            Part::Tagged(sort, number) => {
                let term = match sort {
                    Sort::Word => Part::Word(*number),
                    _ => Part::Number(*number),
                };
                (Some(Name::Text(sort_name(sort))), term)
            }
            Part::Value(Value::List(list)) => {
                (None, Part::Value(list.get(at).expect("an element")))
            }
            Part::Value(Value::Object(object)) => {
                let (name, member) = object.ids().nth(at).expect("a member");
                (
                    Some(Name::Text(name)),
                    Part::Value(self.document.values.get(member)),
                )
            }
            _ => unreachable!("a scalar has no members"),
        })
    }

    fn name<'n>(&'n self, name: &'n Name<'d>) -> &'n str {
        match name {
            Name::Text(text) => text,
            Name::Key(predicate) => &self.keys[*predicate as usize],
            Name::Word(word) => self.document.words.get(*word),
            Name::Shared(text) => text,
        }
    }
}
