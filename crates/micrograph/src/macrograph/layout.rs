use std::sync::Arc;

use crate::overlay::error::Read;
use crate::overlay::json::write_string;
use crate::overlay::ordered::Json;
use crate::util::i_json::{GRAPH_MAX_DEPTH, i_json_text};
use crate::util::js::{compare_code_units, number};
use crate::util::pieces::units;
use crate::work::Fail;

const WIDTH: i64 = 80;

/// A member's name, most of them the grammar's own.
#[derive(Clone)]
pub enum Name {
    Static(&'static str),
    Shared(Arc<str>),
}

impl Name {
    pub fn as_str(&self) -> &str {
        match self {
            Name::Static(name) => name,
            Name::Shared(name) => name,
        }
    }
}

pub enum Shape {
    Scalar,
    List(usize),
    Object(usize),
}

/// What a layout reads, a part at a time, as often as a line may hold it.
pub trait Tree {
    type Part: Clone;

    /// `sorted`: an object's members are in code-unit order of their names.
    fn shape(&mut self, part: &Self::Part, sorted: bool) -> Read<Shape>;

    /// A scalar's JSON.
    fn scalar(&mut self, part: &Self::Part, out: &mut String);

    /// A list's element or an object's member, by its index; an element has no name.
    fn member(
        &mut self,
        part: &Self::Part,
        sorted: bool,
        at: usize,
    ) -> Read<(Option<Name>, Self::Part)>;
}

// Members below these keep code-unit order, whatever order a host gave them in.
fn sorts_below(sorted: bool, name: Option<&Name>) -> bool {
    sorted || name.is_some_and(|name| matches!(name.as_str(), "overlays" | "claims" | "value"))
}

struct Frame<P> {
    part: P,
    len: usize,
    next: usize,
    sorted: bool,
    list: bool,
    indent: usize,
    depth: usize,
}

/// JSON, each list and object on one line where it fits in 80 columns, the
/// rest a member to a line, written a line at a time.
pub struct Layout<P> {
    root: Option<P>,
    stack: Vec<Frame<P>>,
    ended: bool,
}

fn spaces(out: &mut String, count: usize) {
    out.extend(std::iter::repeat_n(' ', count));
}

impl<P: Clone> Layout<P> {
    pub fn new(root: P) -> Layout<P> {
        Layout {
            root: Some(root),
            stack: Vec::new(),
            ended: false,
        }
    }

    /// Writes the next line, or the end of the last; false once it has ended.
    pub fn advance<T: Tree<Part = P>>(&mut self, tree: &mut T, out: &mut String) -> Read<bool> {
        if let Some(root) = self.root.take() {
            self.place(tree, &root, false, WIDTH, 0, 0, out)?;
            return Ok(true);
        }
        let Some(frame) = self.stack.last_mut() else {
            if self.ended {
                return Ok(false);
            }
            self.ended = true;
            out.push('\n');
            return Ok(true);
        };
        if frame.next == frame.len {
            let Frame { indent, list, .. } = *frame;
            self.stack.pop();
            out.push('\n');
            spaces(out, indent);
            out.push(if list { ']' } else { '}' });
            return Ok(true);
        }
        let at = frame.next;
        frame.next += 1;
        let last = frame.next == frame.len;
        let (part, sorted, indent, depth) =
            (frame.part.clone(), frame.sorted, frame.indent, frame.depth);
        let (name, member) = tree.member(&part, sorted, at)?;
        let inner = indent + 2;
        out.push_str(if at == 0 { "\n" } else { ",\n" });
        spaces(out, inner);
        let key = out.len();
        if let Some(name) = &name {
            write_string(name.as_str(), out);
            out.push_str(": ");
        }
        let room = WIDTH - (inner + units(&out[key..])) as i64 - i64::from(!last);
        let below = sorts_below(sorted, name.as_ref());
        self.place(tree, &member, below, room, inner, depth + 1, out)?;
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    fn place<T: Tree<Part = P>>(
        &mut self,
        tree: &mut T,
        part: &P,
        sorted: bool,
        room: i64,
        indent: usize,
        depth: usize,
        out: &mut String,
    ) -> Read<()> {
        let (len, list) = match tree.shape(part, sorted)? {
            Shape::Scalar => {
                tree.scalar(part, out);
                return Ok(());
            }
            Shape::List(len) => (len, true),
            Shape::Object(len) => (len, false),
        };
        if depth == GRAPH_MAX_DEPTH {
            return Err(too_deep().into());
        }
        if one_line(tree, part, sorted, room, out)? {
            return Ok(());
        }
        if len == 0 {
            out.push_str(if list { "[]" } else { "{}" });
            return Ok(());
        }
        out.push(if list { '[' } else { '{' });
        self.stack.push(Frame {
            part: part.clone(),
            len,
            next: 0,
            sorted,
            list,
            indent,
            depth,
        });
        Ok(())
    }
}

fn too_deep() -> Fail {
    Fail::Type(format!("A macrograph nests deeper than {GRAPH_MAX_DEPTH}"))
}

// Appends `part` on one line if it fits in `room`, reading no further than
// the line, so laying out a large document stays linear.
fn one_line<T: Tree>(
    tree: &mut T,
    part: &T::Part,
    sorted: bool,
    room: i64,
    out: &mut String,
) -> Read<bool> {
    let start = out.len();
    let shape = tree.shape(part, sorted)?;
    if let Shape::Scalar = shape {
        tree.scalar(part, out);
        let fits = units(&out[start..]) as i64 <= room;
        if !fits {
            out.truncate(start);
        }
        return Ok(fits);
    }
    if room < 2 {
        return Ok(false);
    }
    let (len, list) = match shape {
        Shape::List(len) => (len, true),
        Shape::Object(len) => (len, false),
        Shape::Scalar => unreachable!("a scalar is written above"),
    };
    if len == 0 {
        out.push_str(if list { "[]" } else { "{}" });
        return Ok(true);
    }
    out.push_str(if list { "[" } else { "{ " });
    let mut used: i64 = if list { 2 } else { 4 };
    for at in 0..len {
        let (name, member) = tree.member(part, sorted, at)?;
        let lead = out.len();
        if at > 0 {
            out.push_str(", ");
        }
        if let Some(name) = &name {
            write_string(name.as_str(), out);
            out.push_str(": ");
        }
        let left = room - used - units(&out[lead..]) as i64;
        if !one_line(tree, &member, sorts_below(sorted, name.as_ref()), left, out)? {
            out.truncate(start);
            return Ok(false);
        }
        used += units(&out[lead..]) as i64;
    }
    out.push_str(if list { "]" } else { " }" });
    Ok(true)
}

/// A JSON value with its objects' members in the order `JSON.parse` gives
/// them, each object's code-unit order beside it.
#[derive(Clone)]
pub enum JsonPart {
    Null,
    Bool(bool),
    Number(f64),
    Text(Arc<str>),
    List(Arc<[JsonPart]>),
    Object {
        members: Arc<[(Arc<str>, JsonPart)]>,
        sorted: Arc<[u32]>,
    },
}

impl From<&Json> for JsonPart {
    fn from(json: &Json) -> JsonPart {
        match json {
            Json::Null => JsonPart::Null,
            Json::Bool(flag) => JsonPart::Bool(*flag),
            Json::Number(value) => JsonPart::Number(*value),
            Json::String(text) => JsonPart::Text(text.as_str().into()),
            Json::Array(elements) => JsonPart::List(elements.iter().map(JsonPart::from).collect()),
            Json::Object(members) => {
                let mut sorted: Vec<u32> = (0..members.len() as u32).collect();
                sorted.sort_by(|&x, &y| {
                    compare_code_units(&members[x as usize].0, &members[y as usize].0)
                });
                JsonPart::Object {
                    members: members
                        .iter()
                        .map(|(name, member)| (name.as_str().into(), JsonPart::from(member)))
                        .collect(),
                    sorted: sorted.into(),
                }
            }
        }
    }
}

impl JsonPart {
    pub fn shape(&self) -> Shape {
        match self {
            JsonPart::List(elements) => Shape::List(elements.len()),
            JsonPart::Object { members, .. } => Shape::Object(members.len()),
            _ => Shape::Scalar,
        }
    }

    pub fn scalar(&self, out: &mut String) {
        match self {
            JsonPart::Null => out.push_str("null"),
            JsonPart::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
            JsonPart::Number(value) => out.push_str(&number(*value)),
            JsonPart::Text(text) => write_string(text, out),
            JsonPart::List(_) | JsonPart::Object { .. } => {
                unreachable!("only a scalar is written whole")
            }
        }
    }

    pub fn member(&self, sorted: bool, at: usize) -> (Option<Name>, JsonPart) {
        match self {
            JsonPart::List(elements) => (None, elements[at].clone()),
            JsonPart::Object {
                members,
                sorted: order,
            } => {
                let (name, member) = &members[if sorted { order[at] as usize } else { at }];
                (Some(Name::Shared(name.clone())), member.clone())
            }
            _ => unreachable!("a scalar has no members"),
        }
    }
}

impl Tree for () {
    type Part = JsonPart;

    fn shape(&mut self, part: &JsonPart, _: bool) -> Read<Shape> {
        Ok(part.shape())
    }

    fn scalar(&mut self, part: &JsonPart, out: &mut String) {
        part.scalar(out);
    }

    fn member(
        &mut self,
        part: &JsonPart,
        sorted: bool,
        at: usize,
    ) -> Read<(Option<Name>, JsonPart)> {
        Ok(part.member(sorted, at))
    }
}

/// `text`, a JSON value, laid out as a macrograph is.
pub fn lay_out(text: &str) -> Read<String> {
    i_json_text(text.as_bytes())
        .map_err(|problem| Fail::Type(format!("A macrograph {problem}")))?;
    let json: Json = serde_json::from_str(text)
        .map_err(|problem| Fail::Text(format!("The text is no JSON: {problem}")))?;
    let mut layout = Layout::new(JsonPart::from(&json));
    let mut out = String::new();
    while layout.advance(&mut (), &mut out)? {}
    Ok(out)
}

/// `part` as `JSON.stringify` writes it, its members in the layout's order.
pub fn compact<T: Tree>(tree: &mut T, part: &T::Part, sorted: bool, out: &mut String) -> Read<()> {
    let (len, list) = match tree.shape(part, sorted)? {
        Shape::Scalar => {
            tree.scalar(part, out);
            return Ok(());
        }
        Shape::List(len) => (len, true),
        Shape::Object(len) => (len, false),
    };
    out.push(if list { '[' } else { '{' });
    for at in 0..len {
        if at > 0 {
            out.push(',');
        }
        let (name, member) = tree.member(part, sorted, at)?;
        if let Some(name) = &name {
            write_string(name.as_str(), out);
            out.push(':');
        }
        compact(tree, &member, sorts_below(sorted, name.as_ref()), out)?;
    }
    out.push(if list { ']' } else { '}' });
    Ok(())
}
