use crate::graph::nodes::slots_of;
use crate::graph::records::Records;
use crate::spec::{Arity, Spec};
use crate::util::interner::Symbol;
use crate::util::refine::{Rankable, rank_in_order};

/// Each of the `present` nodes' class under §5, as a rank; ranks are equal
/// exactly for alike nodes, in no order beyond that.
pub(crate) fn alike_ranks(spec: &Spec, records: &Records, present: &[i32]) -> Vec<u32> {
    let mut index_of = vec![-1i32; records.size];
    for (index, &at) in present.iter().enumerate() {
        index_of[at as usize] = index as i32;
    }
    let mut nodes = Rankable::new();
    for &at in present {
        for (slot, declared) in slots_of(spec, records, at).iter().enumerate() {
            for &to in records.list(at, slot) {
                nodes.target(index_of[to as usize]);
            }
            nodes.end_list(declared.arity != Arity::Set);
        }
        nodes.end_node();
    }
    let label = |index: u32| {
        let at = present[index as usize];
        let strings = records.strings_of(at).iter();
        (
            records.kind_of(at),
            records.form_of(at),
            strings.map(|string| string.map(Symbol::first_seen)),
        )
    };
    rank_in_order(&nodes, |a, b| {
        let ((kind, form, strings), (other_kind, other_form, other_strings)) = (label(a), label(b));
        (kind, form)
            .cmp(&(other_kind, other_form))
            .then_with(|| strings.cmp(other_strings))
    })
}
