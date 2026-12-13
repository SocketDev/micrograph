use std::sync::Arc;

use super::{Numbering, Store};
use crate::graph::records::Records;
use crate::graph::unknown::UnknownParts;
use crate::spec::{Arity, ParseStep, Spec};
use crate::util::interner::Symbol;
use crate::work::{Done, error};

/// The first `size` nodes a store held, read while the store goes on writing.
#[derive(Clone)]
pub struct Prefix {
    pub(super) spec: Arc<Spec>,
    pub(super) rows: Arc<Records>,
    pub(super) size: usize,
    pub(super) numbered: Option<Arc<Numbering>>,
    pub(super) read: Option<Arc<Numbering>>,
    pub(super) written: Option<Arc<Numbering>>,
    pub(super) cuts: usize,
    // Whether its records are just those of the document the store loaded.
    pub(super) as_read: bool,
    pub(super) unknown: UnknownParts,
}

impl Prefix {
    pub fn size(&self) -> usize {
        self.size
    }

    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    /// How many roll-backs had dropped nodes when it was taken.
    pub fn cuts(&self) -> usize {
        self.cuts
    }

    /// The numbering of the document the store loaded, if it is unchanged since.
    pub fn read(&self) -> Option<&Arc<Numbering>> {
        self.read.as_ref()
    }

    pub fn shared_spec(&self) -> &Arc<Spec> {
        &self.spec
    }

    /// Rows past `size` may follow.
    pub fn records(&self) -> &Records {
        &self.rows
    }

    /// Whether it carries the store's own numbering.
    pub fn is_numbered(&self) -> bool {
        self.numbered.is_some()
    }

    pub fn numbering(&self) -> Done<Arc<Numbering>> {
        match &self.numbered {
            Some(numbered) => Ok(numbered.clone()),
            None => Ok(Arc::new(self.number()?)),
        }
    }

    /// The numbering §6 gives: the loaded document's own when the document is
    /// in that order, which loading does not check.
    pub fn canonical_numbering(&self) -> Done<Arc<Numbering>> {
        match (&self.written, &self.read) {
            (Some(written), _) => Ok(written.clone()),
            (None, Some(read)) => {
                let canonical = self.number()?;
                Ok(match canonical.tables == read.tables {
                    true => read.clone(),
                    false => Arc::new(canonical),
                })
            }
            (None, None) => self.numbering(),
        }
    }

    /// Its nodes as `Records::parse` reads the document they write at
    /// `numbering`: the store's own rows where it holds just that document.
    pub fn numbered_records(&self, numbering: &Arc<Numbering>) -> Done<Arc<Records>> {
        let as_read = self.as_read
            && self
                .read
                .as_ref()
                .is_some_and(|read| Arc::ptr_eq(read, numbering));
        if as_read {
            return Ok(self.rows.clone());
        }
        let spec = &self.spec;
        let rows = &self.rows;
        let mut copied = Records::reserved_like(rows, self.size);
        let mut interned: Vec<Option<Symbol>> = vec![None; rows.string_count() + 1];
        let mut strings = Vec::new();
        let mut lists: Vec<Vec<i32>> = Vec::new();
        for node in numbering.order(spec) {
            let Some(form_at) = rows.form_of(node) else {
                return error(format!("Node {node} has no form"));
            };
            let kind = &spec.kinds[rows.kind_of(node) as usize];
            let form = &kind.forms[form_at];
            strings.clear();
            strings.resize(kind.strings.len(), None);
            lists.resize_with(form.slots.len(), Vec::new);
            lists.iter_mut().for_each(Vec::clear);
            // In the order a reader interns them, so string ids match too.
            for step in &form.parse {
                match *step {
                    ParseStep::String { string } => {
                        if let Some(symbol) = rows.symbol(node, string) {
                            strings[string] =
                                Some(copy_symbol(&mut copied, &mut interned, rows, symbol)?);
                        }
                    }
                    ParseStep::Slot { slot } => {
                        let list = &mut lists[slot];
                        for &target in rows.list(node, slot) {
                            let Some(at) = numbering.position(target) else {
                                return error(format!("Node {target} is not numbered"));
                            };
                            list.push(at as i32);
                        }
                        if form.slots[slot].arity == Arity::Set {
                            list.sort_unstable();
                        }
                    }
                }
            }
            if let Some(label) = rows.symbol(node, kind.strings.len()) {
                strings.push(Some(copy_symbol(&mut copied, &mut interned, rows, label)?));
            }
            copied.push_row(
                kind.index,
                form_at,
                &strings,
                lists[..form.slots.len()].iter().map(Vec::as_slice),
            );
        }
        copied.shrink_to_fit();
        Ok(Arc::new(copied))
    }
}

fn copy_symbol(
    copied: &mut Records,
    interned: &mut [Option<Symbol>],
    rows: &Records,
    symbol: Symbol,
) -> Done<Symbol> {
    let at = symbol.first_seen() as usize;
    if let Some(copy) = interned[at] {
        return Ok(copy);
    }
    let copy = copied.intern(rows.resolve(symbol))?;
    interned[at] = Some(copy);
    Ok(copy)
}

impl Store {
    /// What the first `size` nodes are, apart from later writes.
    pub fn prefix(&self, size: usize) -> Done<Prefix> {
        self.holds(size)?;
        let current = size == self.size();
        Ok(Prefix {
            spec: self.shared_spec().clone(),
            rows: self.builder.shared_records().clone(),
            size,
            numbered: self.numbered.clone().filter(|_| current),
            read: self.read.clone().filter(|_| current),
            written: self.written.clone().filter(|_| current),
            cuts: self.cuts.len(),
            as_read: current && self.read.is_some() && !self.builder.touched,
            unknown: self.unknown.clone(),
        })
    }

    /// The numbering §6 gives the first `size` nodes, kept as `numbering` keeps it.
    pub fn canonical_numbering(&mut self, size: usize) -> Done<Arc<Numbering>> {
        let prefix = self.prefix(size)?;
        let numbering = prefix.canonical_numbering()?;
        self.keep_written(&prefix, &numbering);
        Ok(numbering)
    }

    /// Keeps a prefix's numbering, unless the store changed since.
    pub fn keep_numbering(&mut self, prefix: &Prefix, numbering: &Arc<Numbering>) {
        if self.unchanged_since(prefix) && self.numbered.is_none() {
            self.numbered = Some(numbering.clone());
        }
    }

    /// Keeps a prefix's §6 numbering, unless the store changed since.
    pub fn keep_written(&mut self, prefix: &Prefix, numbering: &Arc<Numbering>) {
        self.keep_numbering(prefix, numbering);
        if self.unchanged_since(prefix) && self.read.is_some() && self.written.is_none() {
            self.written = Some(numbering.clone());
        }
    }

    fn unchanged_since(&self, prefix: &Prefix) -> bool {
        prefix.size == self.size() && Arc::ptr_eq(&prefix.rows, self.builder.shared_records())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::Store;
    use crate::spec::Spec;
    use crate::store::Table;

    #[test]
    fn numbering_gives_each_position_s_node() {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
        let read = |path: &str| std::fs::read_to_string(format!("{corpus}{path}")).expect(path);
        let spec = Arc::new(Spec::compile(&read("specs/micro-sbom.json")).expect("a spec"));
        let mut store = Store::new(spec.clone());
        let numbering = store
            .load(read("documents/spec-example.json").as_bytes())
            .expect("loads");
        let order: Vec<i32> = numbering.order(&spec).collect();
        for (position, &node) in order.iter().enumerate() {
            assert_eq!(numbering.node(&spec, position), Some(node));
            assert_eq!(numbering.position(node), Some(position));
        }
        assert_eq!(numbering.node(&spec, order.len()), None);
    }

    #[test]
    fn a_renumbering_positions_each_node_as_its_tables_list_it() {
        let spec = Arc::new(Spec::compile(crate::testing::ROUTES).expect("a spec"));
        let mut store = Store::new(spec.clone());
        let loaded = store
            .load(br#"{"spec": "routes", "version": 1, "s": [{"n": [1]}, {}], "r": [{"s": [0]}]}"#)
            .expect("loads");
        let renumbered = store
            .prefix(store.size())
            .expect("a prefix")
            .number()
            .expect("numbered");
        let order: Vec<i32> = renumbered.order(&spec).collect();
        assert_ne!(order, loaded.order(&spec).collect::<Vec<_>>());
        for (position, &node) in order.iter().enumerate() {
            assert_eq!(renumbered.node(&spec, position), Some(node));
            assert_eq!(renumbered.position(node), Some(position));
        }
        assert_ne!(renumbered.tables, loaded.tables);
        let runs = |len| Table::Run { first: 1, len };
        assert_eq!(runs(3), Table::Nodes(vec![1, 2, 3]));
        assert_ne!(runs(2), Table::Nodes(vec![1, 2, 3]));
        assert_ne!(runs(3), Table::Nodes(vec![1, 3, 2]));
    }

    #[test]
    fn a_loaded_document_keeps_its_numbering_only_in_canonical_order_and_finds_it_once() {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
        let read = |path: &str| std::fs::read_to_string(format!("{corpus}{path}")).expect(path);
        let spec = Arc::new(Spec::compile(&read("specs/micro-sbom.json")).expect("a spec"));
        for (name, own) in [
            ("generated-1", true),
            ("reordered-modules", false),
            ("reordered-producers", false),
        ] {
            let mut store = Store::new(spec.clone());
            let loaded = store
                .load(read(&format!("format/micrographs/{name}.json")).as_bytes())
                .expect("loads");
            let canonical = store.canonical_numbering(store.size()).expect("numbered");
            assert_eq!(Arc::ptr_eq(&canonical, &loaded), own, "{name}");
            let again = store.canonical_numbering(store.size()).expect("numbered");
            assert!(Arc::ptr_eq(&again, &canonical), "{name}");
            let mark = store.mark();
            store
                .add_document(
                    read("format/micrographs/generated-2.json").as_bytes(),
                    false,
                )
                .expect("adds");
            assert!(store.size() > mark.size(), "{name}");
            store.roll_back(mark);
            let numbering = store.numbering(store.size()).expect("numbered");
            assert!(Arc::ptr_eq(&numbering, &loaded), "{name}");
            let rolled = store.canonical_numbering(store.size()).expect("numbered");
            assert_eq!(rolled.tables, canonical.tables, "{name}");
            assert_eq!(Arc::ptr_eq(&rolled, &loaded), own, "{name}");
            let prefix = store.prefix(store.size()).expect("a prefix");
            assert_eq!(
                canonical.tables,
                prefix.number().expect("numbered").tables,
                "{name}"
            );
        }
    }

    #[test]
    fn numbered_records_keep_labels_however_numbered() {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
        let read = |path: &str| std::fs::read_to_string(format!("{corpus}{path}")).expect(path);
        let spec = Spec::compile(&read("specs/micro-sbom.json")).expect("a spec");
        #[derive(serde::Deserialize)]
        struct Case<'a> {
            name: String,
            #[serde(borrow)]
            document: &'a serde_json::value::RawValue,
        }
        let lines = read("format/extension.jsonl");
        let case = lines
            .lines()
            .map(|line| serde_json::from_str::<Case>(line).expect("a case"))
            .find(|case| case.name == "W8/new-member-tells-apart")
            .expect("the case");
        let mut store = Store::new(Arc::new(spec));
        let numbering = store.load(case.document.get().as_bytes()).expect("loads");
        let prefix = store.prefix(store.size()).expect("a prefix");
        let texts = |records: &crate::graph::records::Records| -> Vec<Vec<Option<String>>> {
            (0..records.size as i32)
                .map(|node| {
                    records
                        .strings_of(node)
                        .iter()
                        .map(|symbol| symbol.map(|symbol| records.resolve(symbol).to_string()))
                        .collect()
                })
                .collect()
        };
        let as_read = prefix.numbered_records(&numbering).expect("numbered");
        let renumbered = Arc::new(prefix.number().expect("numbered"));
        let rebuilt = prefix.numbered_records(&renumbered).expect("numbered");
        assert!(!Arc::ptr_eq(&as_read, &rebuilt));
        assert_eq!(texts(&as_read), texts(&rebuilt));
    }
}
