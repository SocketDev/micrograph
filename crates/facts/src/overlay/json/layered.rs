use super::{Candidate, Elements, Id, Members, Node, Pool, ValueCopies, Values, View, number_node};
use crate::util::interner::Symbol;
use crate::util::js::compare_code_units;
use crate::work::{Done, error};

/// Values added over a base pool for one task, numbered after the base's:
/// its own ids past the base's ids and its own symbols past the base's.
pub struct Top {
    // Its nodes hold ids and symbols of both layers, so only `Layered` reads it.
    values: Pool,
    // The base's edition, ids and symbols, which it numbers after.
    edition: u64,
    ids: u32,
    symbols: u32,
}

fn numbered(count: usize) -> Done<u32> {
    u32::try_from(count).or_else(|_| error("The overlays hold more distinct values than ids"))
}

impl Top {
    pub fn over(base: &Pool) -> Done<Top> {
        Ok(Top {
            values: Pool::default(),
            edition: base.edition,
            ids: numbered(base.len())?,
            symbols: numbered(base.strings.count())?,
        })
    }
}

/// A base pool's values beneath a top's, in one space of ids and symbols in
/// which equal values have one id, whichever layer holds them: a value is
/// added to the top only where the base does not hold it.
pub struct Layered<'a> {
    base: &'a Pool,
    top: &'a mut Top,
}

impl<'a> Layered<'a> {
    /// Indexes `base` to find its values; the index stays until `base.drop_index()`.
    pub fn new(base: &'a mut Pool, top: &'a mut Top) -> Done<Layered<'a>> {
        let begun = (
            base.edition,
            numbered(base.len())?,
            numbered(base.strings.count())?,
        );
        if begun != (top.edition, top.ids, top.symbols) {
            return error("Values are laid over another pool than they were begun over");
        }
        base.index();
        Ok(Layered { base, top })
    }

    fn top_id(&self, id: Id) -> Option<Id> {
        id.0.checked_sub(self.top.ids).map(Id)
    }

    fn top_symbol(&self, symbol: Symbol) -> Option<Symbol> {
        let past = symbol.first_seen().checked_sub(self.top.symbols)?;
        (past > 0).then(|| Symbol::from_first_seen(past + 1))
    }

    // The top's own symbol `at`, which `symbol` numbered within reach.
    fn symbol_of_top(&self, at: Symbol) -> Symbol {
        Symbol::from_first_seen(at.first_seen() - 1 + self.top.symbols)
    }

    fn lifted(&self, at: Id) -> Done<Id> {
        match self.top.ids.checked_add(at.0) {
            Some(id) => Ok(Id(id)),
            None => error("The overlays hold more distinct values than ids"),
        }
    }

    fn in_base(&self, candidate: &Candidate) -> Option<Id> {
        let base_id = |id: Id| id.0 < self.top.ids;
        let base_symbol = |symbol: Symbol| symbol.first_seen() <= self.top.symbols;
        let based = match candidate {
            Candidate::Scalar(Node::Text(symbol)) => base_symbol(*symbol),
            Candidate::Scalar(_) => true,
            Candidate::Array(elements) => elements.iter().all(base_id),
            Candidate::Object(members) => members
                .iter()
                .all(|(name, member)| base_symbol(name) && base_id(member)),
        };
        if !based {
            return None;
        }
        self.base.found_candidate(candidate)
    }

    fn intern(&mut self, candidate: Candidate) -> Done<Id> {
        if let Some(id) = self.in_base(&candidate) {
            return Ok(id);
        }
        let at = self.top.values.intern(candidate)?;
        self.lifted(at)
    }

    fn absent(&mut self) -> Done<Id> {
        match self.base.absent {
            Some(absent) => Ok(absent),
            None => {
                let at = self.top.values.absent()?;
                self.lifted(at)
            }
        }
    }

    /// The value `id` of `from`, here. `adopted` maps values of `from`
    /// adopted already, so it lasts as long as `from` and the top do.
    pub fn adopt(&mut self, from: &Pool, id: Id, adopted: &mut ValueCopies) -> Done<Id> {
        if let Some(&known) = adopted.get(&id) {
            return Ok(known);
        }
        let here = match from.view(id) {
            View::Absent => self.absent()?,
            View::Null => self.intern(Candidate::Scalar(Node::Null))?,
            View::Bool(flag) => self.intern(Candidate::Scalar(if flag {
                Node::True
            } else {
                Node::False
            }))?,
            View::Number(value) => self.number(value)?,
            View::Text(text) => self.text(text)?,
            View::Array(elements) => {
                let ids = elements
                    .iter()
                    .map(|element| self.adopt(from, element, adopted))
                    .collect::<Done<Vec<_>>>()?;
                self.array(&ids)?
            }
            View::Object(members) => {
                let mut ids = Vec::with_capacity(members.len());
                for (name, member) in members.iter() {
                    ids.push((
                        self.symbol(from.name(name))?,
                        self.adopt(from, member, adopted)?,
                    ));
                }
                self.object(ids)?
            }
        };
        adopted.insert(id, here);
        Ok(here)
    }
}

impl Values for Layered<'_> {
    fn view(&self, id: Id) -> View<'_> {
        let Some(at) = self.top_id(id) else {
            return self.base.view(id);
        };
        match self.top.values.nodes.get(at.index()) {
            Node::Text(symbol) => View::Text(self.name(symbol)),
            _ => self.top.values.view(at),
        }
    }

    fn is_absent(&self, id: Id) -> bool {
        match self.top_id(id) {
            Some(at) => self.top.values.is_absent(at),
            None => self.base.is_absent(id),
        }
    }

    fn name(&self, symbol: Symbol) -> &str {
        match self.top_symbol(symbol) {
            Some(at) => self.top.values.strings.resolve(at),
            None => self.base.name(symbol),
        }
    }

    fn known_symbol(&self, name: &str) -> Option<Symbol> {
        self.base.known_symbol(name).or_else(|| {
            let at = self.top.values.strings.get(name)?;
            Some(self.symbol_of_top(at))
        })
    }

    fn symbol(&mut self, name: &str) -> Done<Symbol> {
        if let Some(symbol) = self.base.known_symbol(name) {
            return Ok(symbol);
        }
        let at = self.top.values.strings.intern(name)?;
        if (at.first_seen() - 1)
            .checked_add(self.top.symbols)
            .is_none()
        {
            return error("The overlays hold more distinct strings than ids");
        }
        Ok(self.symbol_of_top(at))
    }

    fn number(&mut self, value: f64) -> Done<Id> {
        self.intern(Candidate::Scalar(number_node(value)?))
    }

    fn text(&mut self, value: &str) -> Done<Id> {
        let symbol = self.symbol(value)?;
        self.intern(Candidate::Scalar(Node::Text(symbol)))
    }

    fn array(&mut self, elements: &[Id]) -> Done<Id> {
        self.intern(Candidate::Array(Elements::Many(elements)))
    }

    fn object(&mut self, mut members: Vec<(Symbol, Id)>) -> Done<Id> {
        members.sort_by(|(x, _), (y, _)| compare_code_units(self.name(*x), self.name(*y)));
        self.intern(Candidate::Object(Members::pairs(&members)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(pool: &mut Pool, text: &str) -> Id {
        pool.parse(text).expect("held").expect("JSON")
    }

    fn base() -> (Pool, Id) {
        let mut base = Pool::default();
        let value = parsed(&mut base, r#"{"b":[1,"x"],"c":null}"#);
        base.drop_index();
        (base, value)
    }

    #[test]
    fn gives_equal_values_one_id_whichever_layer_holds_them() {
        let (mut base, kept) = base();
        let mut held = Pool::default();
        let same = parsed(&mut held, r#"{"c":null,"b":[1,"x"]}"#);
        let other = parsed(&mut held, r#"[{"b":[1,"x"],"c":null},"y"]"#);
        let mut top = Top::over(&base).expect("a top");
        let mut layered = Layered::new(&mut base, &mut top).expect("layers");
        let adopted = &mut ValueCopies::default();
        assert_eq!(layered.adopt(&held, same, adopted).expect("adopted"), kept);
        let other_here = layered.adopt(&held, other, adopted).expect("adopted");
        assert!(other_here.index() >= layered.base.len());
        let (one, x) = (layered.number(1.0).expect("a number"), layered.text("x"));
        let list = layered.array(&[one, x.expect("a text")]).expect("a list");
        let (b, c) = (layered.symbol("b"), layered.symbol("c"));
        let null = layered.intern(Candidate::Scalar(Node::Null)).expect("null");
        let built = layered.object(vec![(c.expect("c"), null), (b.expect("b"), list)]);
        assert_eq!(built.expect("an object"), kept);
        let y = layered.text("y").expect("a text");
        assert_eq!(layered.array(&[kept, y]).expect("a list"), other_here);
        assert_eq!(layered.canonical(other_here), held.canonical(other));
    }

    #[test]
    fn numbers_names_the_base_lacks_after_its_own() {
        let (mut base, kept) = base();
        let mut top = Top::over(&base).expect("a top");
        let mut layered = Layered::new(&mut base, &mut top).expect("layers");
        let b = layered.symbol("b").expect("b");
        assert_eq!(layered.known_symbol("b"), Some(b));
        assert_eq!(layered.known_symbol("a"), None);
        let a = layered.symbol("a").expect("a");
        assert!(a.first_seen() > b.first_seen());
        assert_eq!((layered.name(a), layered.name(b)), ("a", "b"));
        assert_eq!(layered.known_symbol("a"), Some(a));
        let two = layered.number(2.0).expect("a number");
        let mixed = layered
            .object(vec![(b, kept), (a, two)])
            .expect("an object");
        assert_eq!(layered.member(mixed, b), Some(kept));
        assert_eq!(
            layered.canonical(mixed),
            r#"{"a":2,"b":{"b":[1,"x"],"c":null}}"#
        );
    }

    #[test]
    fn refuses_a_base_other_than_its_top_was_begun_over() {
        let (mut base, _) = base();
        let mut top = Top::over(&base).expect("a top");
        let mark = base.mark();
        parsed(&mut base, "2");
        assert!(Layered::new(&mut base, &mut top).is_err());
        base.truncate(mark);
        assert!(Layered::new(&mut base, &mut top).is_err());
        let (mut alike, _) = self::base();
        assert!(Layered::new(&mut alike, &mut top).is_err());
    }

    #[test]
    fn keeps_absent_apart_from_null() {
        for base_absent in [false, true] {
            let (mut base, _) = base();
            if base_absent {
                base.absent().expect("an absent value");
            }
            let mut held = Pool::default();
            let absent = held.absent().expect("an absent value");
            let null = held.null().expect("null");
            let a = held.symbol("a").expect("a");
            let entry = held.object(vec![(a, absent)]).expect("an object");
            let mut top = Top::over(&base).expect("a top");
            let mut layered = Layered::new(&mut base, &mut top).expect("layers");
            let adopted = &mut ValueCopies::default();
            let (absent, null) = (
                layered.adopt(&held, absent, adopted),
                layered.adopt(&held, null, adopted),
            );
            let (absent, null) = (absent.expect("adopted"), null.expect("adopted"));
            assert_ne!(absent, null);
            assert!(layered.is_absent(absent) && !layered.is_absent(null));
            assert_eq!(absent.index() < layered.base.len(), base_absent);
            let entry = layered.adopt(&held, entry, adopted).expect("adopted");
            assert_eq!(layered.canonical(entry), "{}");
        }
    }
}
