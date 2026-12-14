use std::sync::Arc;

use crate::overlay::error::Read;
use crate::overlay::json::write_string;
use crate::overlay::ordered::Json;
use crate::util::i_json::{GRAPH_MAX_DEPTH, i_json_text};
use crate::util::js::{compare_code_units, number};
use crate::util::pieces::units;
use crate::work::Fail;

const WIDTH: i64 = 80;

#[derive(Clone, Copy)]
pub enum Shape {
    Scalar,
    List(usize),
    Object(usize),
}

/// What a layout reads, a part at a time, as often as a line may hold it.
pub trait Tree {
    type Name;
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
    ) -> Read<(Option<Self::Name>, Self::Part)>;

    fn name<'n>(&'n self, name: &'n Self::Name) -> &'n str;

    /// Writes `part`'s canonical JSON (§6) where the tree has it whole; false where it does not.
    fn canonical(&mut self, _part: &Self::Part, _out: &mut String) -> bool {
        false
    }
}

// Members below these keep code-unit order, whatever order a host gave them in.
fn sorts_below(sorted: bool, name: Option<&str>) -> bool {
    sorted || name.is_some_and(|name| matches!(name, "overlays" | "claims" | "value"))
}

// Gives whether what `name` names sorts below.
fn write_name<T: Tree>(
    tree: &T,
    sorted: bool,
    name: Option<&T::Name>,
    colon: &str,
    out: &mut String,
) -> bool {
    let Some(name) = name else {
        return sorts_below(sorted, None);
    };
    let name = tree.name(name);
    write_string(name, out);
    out.push_str(colon);
    sorts_below(sorted, Some(name))
}

// What a failed one-line attempt read, so its lines need not read it again:
// each member it built, with the text and UTF-16 units of each that fit.
struct Attempt<N, P> {
    members: Vec<Option<Built<N, P>>>,
    text: String,
}

impl<N, P> Attempt<N, P> {
    fn new() -> Attempt<N, P> {
        Attempt {
            members: Vec::new(),
            text: String::new(),
        }
    }
}

type Built<N, P> = (Option<N>, P, Option<Fit>);

struct Fit {
    from: usize,
    to: usize,
    units: i64,
}

struct Frame<N, P> {
    part: P,
    attempt: Attempt<N, P>,
    len: usize,
    next: usize,
    sorted: bool,
    list: bool,
    indent: usize,
    depth: usize,
}

/// JSON, each list and object on one line where it fits in 80 columns, the
/// rest a member to a line, written a line at a time.
pub struct Layout<N, P> {
    root: Option<P>,
    stack: Vec<Frame<N, P>>,
    // Reused while attempts fit, as only a failed one moves into a frame.
    attempt: Attempt<N, P>,
    ended: bool,
}

fn spaces(out: &mut String, count: usize) {
    out.extend(std::iter::repeat_n(' ', count));
}

impl<N, P: Clone> Layout<N, P> {
    pub fn new(root: P) -> Layout<N, P> {
        Layout {
            root: Some(root),
            stack: Vec::new(),
            attempt: Attempt::new(),
            ended: false,
        }
    }

    /// Writes the next line, or the end of the last; false once it has ended.
    pub fn advance<T: Tree<Name = N, Part = P>>(
        &mut self,
        tree: &mut T,
        out: &mut String,
    ) -> Read<bool> {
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
        let (sorted, indent, depth) = (frame.sorted, frame.indent, frame.depth);
        let (name, member, fit) = match frame.attempt.members.get_mut(at).and_then(Option::take) {
            Some(built) => built,
            None => {
                let (name, member) = tree.member(&frame.part, sorted, at)?;
                (name, member, None)
            }
        };
        let inner = indent + 2;
        out.push_str(if at == 0 { "\n" } else { ",\n" });
        spaces(out, inner);
        let key = out.len();
        let below = write_name(tree, sorted, name.as_ref(), ": ", out);
        let room = WIDTH - (inner + units(&out[key..])) as i64 - i64::from(!last);
        // One line's text does not depend on its room, once it fits; `place` refuses too deep a container.
        match fit {
            Some(fit) if fit.units <= room && depth + 1 < GRAPH_MAX_DEPTH => {
                out.push_str(&frame.attempt.text[fit.from..fit.to]);
            }
            _ => self.place(tree, &member, below, room, inner, depth + 1, out)?,
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    fn place<T: Tree<Name = N, Part = P>>(
        &mut self,
        tree: &mut T,
        part: &P,
        sorted: bool,
        room: i64,
        indent: usize,
        depth: usize,
        out: &mut String,
    ) -> Read<()> {
        let shape = tree.shape(part, sorted)?;
        let (len, list) = match shape {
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
        self.attempt.members.clear();
        self.attempt.text.clear();
        if one_line(
            tree,
            part,
            shape,
            sorted,
            room,
            Some(&mut self.attempt),
            out,
        )?
        .is_some()
        {
            return Ok(());
        }
        if len == 0 {
            out.push_str(if list { "[]" } else { "{}" });
            return Ok(());
        }
        out.push(if list { '[' } else { '{' });
        self.stack.push(Frame {
            part: part.clone(),
            attempt: std::mem::replace(&mut self.attempt, Attempt::new()),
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
    Fail::Type(format!(
        "A readable form nests deeper than {GRAPH_MAX_DEPTH}"
    ))
}

// Appends `part` on one line if it fits in `room`, giving the UTF-16 units
// it took, reading no further than the line, so laying out a large document
// stays linear.
fn one_line<T: Tree>(
    tree: &mut T,
    part: &T::Part,
    shape: Shape,
    sorted: bool,
    room: i64,
    mut attempt: Option<&mut Attempt<T::Name, T::Part>>,
    out: &mut String,
) -> Read<Option<i64>> {
    let start = out.len();
    let (len, list) = match shape {
        Shape::Scalar => {
            tree.scalar(part, out);
            let used = units(&out[start..]) as i64;
            if used > room {
                out.truncate(start);
                return Ok(None);
            }
            return Ok(Some(used));
        }
        Shape::List(len) => (len, true),
        Shape::Object(len) => (len, false),
    };
    // `[]` and `{}`; an element takes a unit at least, a member `"": ` and a unit.
    let least = match (len, list) {
        (0, _) => 2,
        (len, true) => 3 * len,
        (len, false) => 7 * len + 2,
    };
    if room < least as i64 {
        return Ok(None);
    }
    if len == 0 {
        out.push_str(if list { "[]" } else { "{}" });
        return Ok(Some(2));
    }
    out.push_str(if list { "[" } else { "{ " });
    let mut used: i64 = if list { 2 } else { 4 };
    for at in 0..len {
        let (name, member) = tree.member(part, sorted, at)?;
        let lead = out.len();
        if at > 0 {
            out.push_str(", ");
        }
        let below = write_name(tree, sorted, name.as_ref(), ": ", out);
        used += units(&out[lead..]) as i64;
        let shape = tree.shape(&member, below)?;
        let from = out.len();
        let took = one_line(tree, &member, shape, below, room - used, None, out)?;
        if let Some(attempt) = attempt.as_deref_mut() {
            let fit = took.map(|units| Fit {
                from: from - start,
                to: out.len() - start,
                units,
            });
            attempt.members.push(Some((name, member, fit)));
        }
        match took {
            Some(took) => used += took,
            None => {
                if let Some(attempt) = attempt {
                    attempt.text.push_str(&out[start..]);
                }
                out.truncate(start);
                return Ok(None);
            }
        }
    }
    out.push_str(if list { "]" } else { " }" });
    Ok(Some(used))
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

    pub fn member(&self, sorted: bool, at: usize) -> (Option<Arc<str>>, JsonPart) {
        match self {
            JsonPart::List(elements) => (None, elements[at].clone()),
            JsonPart::Object {
                members,
                sorted: order,
            } => {
                let (name, member) = &members[if sorted { order[at] as usize } else { at }];
                (Some(name.clone()), member.clone())
            }
            _ => unreachable!("a scalar has no members"),
        }
    }
}

impl Tree for () {
    type Name = Arc<str>;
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
    ) -> Read<(Option<Arc<str>>, JsonPart)> {
        Ok(part.member(sorted, at))
    }

    fn name<'n>(&'n self, name: &'n Arc<str>) -> &'n str {
        name
    }
}

/// `text`, a JSON value, laid out as a readable form is.
pub fn lay_out(text: &str) -> Read<String> {
    i_json_text(text.as_bytes())
        .map_err(|problem| Fail::Type(format!("A readable form {problem}")))?;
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
        let below = write_name(tree, sorted, name.as_ref(), ":", out);
        compact(tree, &member, below, out)?;
    }
    out.push(if list { ']' } else { '}' });
    Ok(())
}
