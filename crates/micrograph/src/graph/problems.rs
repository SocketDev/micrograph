use crate::graph::document::{Document, Problem, Read, read_document};
use crate::graph::nodes::{forward_break, list_break, node_breaks};
use crate::graph::within::reached_within_breaks;
use crate::spec::{Arity, Spec};
use crate::util::interner::Symbol;
use crate::util::js::number;
use crate::util::lists::{Lists, for_each_strongly_connected};
use crate::util::refine::{Rankable, rank_in_order};
use crate::work::Done;

/// The spec's rules on a document's graph records; overlays are the host's.
/// Breaks of a record's members or targets are reported alone, as later rules
/// read edges.
pub fn core_problems(spec: &Spec, json: &[u8]) -> Done<Vec<Problem>> {
    let Document {
        records,
        codes,
        far,
        mut empty,
        mut problems,
    } = match read_document(spec, json)? {
        Read::Header(problem) => return Ok(vec![problem]),
        Read::Records(document) => *document,
    };
    let rules = &spec.rules;
    let size = records.size;
    let present: Vec<i32> = (0..size as i32).filter(|&at| records.has(at)).collect();
    let form_of = |at: i32| {
        let kind = &spec.kinds[records.kind_of(at) as usize];
        &kind.forms[records.form_of(at).unwrap_or(0)]
    };

    // A target's kind is its type, so a record its form refuses still has one.
    for &at in &present {
        for (slot, declared) in form_of(at).slots.iter().enumerate() {
            for (index, &to) in records.list(at, slot).iter().enumerate() {
                let far = (to == i32::MIN)
                    .then(|| far.get(&(at as usize, slot, index)))
                    .flatten();
                let code = usize::try_from(to).ok().and_then(|to| codes.get(to));
                if far.is_some() || code != Some(&declared.target_kind) {
                    let shown = far.map_or_else(|| to.to_string(), |&far| number(far));
                    problems.push(Problem::at(
                        &rules.target,
                        at as usize,
                        format!("{} names no {} at {shown}", declared.name, declared.target),
                    ));
                }
            }
        }
    }
    drop((codes, far));
    let stopping = [&rules.target, &rules.member, &rules.form];
    if problems
        .iter()
        .any(|problem| stopping.contains(&&problem.rule))
    {
        return Ok(problems);
    }

    empty.sort_unstable();
    let mut empty = empty.into_iter().peekable();
    for &at in &present {
        for rule in node_breaks(spec, &records, at) {
            problems.push(Problem::at(&rule.rule, at as usize, rule.detail.clone()));
        }
        if let Some(detail) = list_break(spec, &records, at) {
            problems.push(Problem::at(&rules.lists, at as usize, detail));
        }
        while let Some((_, slot)) = empty.next_if(|&(record, _)| record == at as usize) {
            let name = &form_of(at).slots[slot].name;
            problems.push(Problem::at(
                &rules.empty_list,
                at as usize,
                format!("{name} is empty"),
            ));
        }
    }

    let of_kind = |kind: i32| -> Vec<i32> {
        present
            .iter()
            .copied()
            .filter(|&at| records.kind_of(at) == kind)
            .collect()
    };
    if let Some(within) = &spec.reached_within {
        let kind = &spec.kinds[within.kind as usize];
        let form = &kind.forms[within.form];
        let target = &form.slots[within.target].target;
        let breaks = reached_within_breaks(
            within,
            &records,
            &of_kind(within.kind),
            &of_kind(within.scope),
        );
        for (workspace, member) in breaks {
            problems.push(Problem::at(
                &within.rule,
                workspace as usize,
                format!(
                    "a {} {} names {target} {member} of no {target} here",
                    form.name, kind.name
                ),
            ));
        }
    }

    let mut acyclic = Lists::default();
    let mut cycle_edges = Lists::default();
    for at in 0..size as i32 {
        if records.has(at) {
            let kind = records.kind_of(at);
            let form = records.form_of(at).unwrap_or(0);
            for slot in 0..form_of(at).slots.len() {
                let cyclic = spec.cycles.edge(kind, form, slot).is_some();
                let in_cycle = spec
                    .references
                    .edge(kind, form, slot)
                    .is_some_and(|edge| edge.within_cycle);
                for &to in records.list(at, slot) {
                    if !cyclic {
                        acyclic.targets.push(to);
                    }
                    if in_cycle {
                        cycle_edges.targets.push(to);
                    }
                }
            }
        }
        for lists in [&mut acyclic, &mut cycle_edges] {
            lists.start.push(lists.targets.len() as i32);
        }
    }
    for_each_strongly_connected(&acyclic, &mut |members| {
        let first = members[0];
        if members.len() > 1 || acyclic.of(first).contains(&first) {
            problems.push(Problem::at(
                &spec.cycles.rule,
                first as usize,
                format!(
                    "a cycle of {} records passes through none of the edges a cycle may pass through",
                    members.len()
                ),
            ));
        }
    });
    drop(acyclic);

    let mut component = vec![-1i32; size];
    let mut components = 0;
    for_each_strongly_connected(&cycle_edges, &mut |members| {
        for &member in members.iter() {
            component[member as usize] = components;
        }
        components += 1;
    });
    for &at in &present {
        let one_cycle = |from: i32, to: i32| component[from as usize] == component[to as usize];
        if let Some(detail) = forward_break(spec, &records, at, one_cycle) {
            problems.push(Problem::at(&spec.references.rule, at as usize, detail));
        }
    }
    drop((component, cycle_edges));

    let mut reached = vec![false; size];
    let mut pending = of_kind(spec.roots);
    while let Some(at) = pending.pop() {
        if reached[at as usize] {
            continue;
        }
        reached[at as usize] = true;
        if records.has(at) {
            for slot in 0..form_of(at).slots.len() {
                pending.extend_from_slice(records.list(at, slot));
            }
        }
    }
    let root = spec
        .kind(spec.roots)
        .map_or("undefined", |kind| kind.name.as_str());
    for &at in &present {
        if !reached[at as usize] {
            problems.push(Problem::at(
                &rules.reachable,
                at as usize,
                format!("not reachable from a {root}"),
            ));
        }
    }

    let mut index_of = vec![-1i32; size];
    for (index, &at) in present.iter().enumerate() {
        index_of[at as usize] = index as i32;
    }
    let mut nodes = Rankable::new();
    for &at in &present {
        for (slot, declared) in form_of(at).slots.iter().enumerate() {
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
    // W8 reads only which records share a rank, so any order of labels will do.
    let ranks = rank_in_order(&nodes, |a, b| {
        let ((kind, form, strings), (other_kind, other_form, other_strings)) = (label(a), label(b));
        (kind, form)
            .cmp(&(other_kind, other_form))
            .then_with(|| strings.cmp(other_strings))
    });
    let mut first_of_class = vec![-1i32; present.len()];
    for (index, rank) in ranks.into_iter().enumerate() {
        let at = present[index];
        let first = &mut first_of_class[rank as usize];
        if *first < 0 {
            *first = at;
        } else {
            problems.push(Problem::at(
                &rules.shared,
                at as usize,
                format!("equal to record {}", *first),
            ));
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::records::Records;
    use crate::testing::ROUTES;
    use crate::util::i_json::GRAPH_MAX_DEPTH;
    use crate::work::Fail;

    fn problems(json: &str) -> Vec<(String, usize, String)> {
        let spec = Spec::compile(ROUTES).expect("a spec");
        core_problems(&spec, json.as_bytes())
            .expect("a document of JSON")
            .into_iter()
            .map(|Problem { rule, at, detail }| (rule, at, detail))
            .collect()
    }

    fn found(rule: &str, at: usize, detail: &str) -> (String, usize, String) {
        (rule.into(), at, detail.into())
    }

    const HEADER: &str = r#"{ "type": "header", "spec": "routes", "version": 1 }"#;

    #[test]
    fn reports_a_document_of_no_records_alone() {
        assert_eq!(
            problems(r#"{ "type": "header" }"#),
            [found("R0", 0, "the document is no array of records")]
        );
    }

    #[test]
    fn refuses_text_that_is_no_json() {
        let spec = Spec::compile(ROUTES).expect("a spec");
        assert!(core_problems(&spec, b"[{").is_err());
    }

    #[test]
    fn reads_values_as_deep_as_the_limit_and_refuses_deeper() {
        let spec = Spec::compile(ROUTES).expect("a spec");
        let nested = |depth: usize| format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
        let doc = |depth: usize| {
            format!(
                r#"[{HEADER}, {{ "type": "stop", "more": {} }}, {{ "type": "route", "starts": [1] }}]"#,
                nested(depth)
            )
        };
        assert_eq!(problems(&doc(GRAPH_MAX_DEPTH - 2)), []);
        let refused = format!("Document text: nests deeper than {GRAPH_MAX_DEPTH}");
        let deeper = doc(GRAPH_MAX_DEPTH - 1);
        assert!(
            matches!(core_problems(&spec, deeper.as_bytes()), Err(Fail::Text(message)) if message == refused)
        );
        assert!(
            matches!(Records::parse(&spec, deeper.as_bytes()), Err(Fail::Text(message)) if message == refused)
        );
    }

    #[test]
    fn refuses_a_repeated_name_and_text_that_is_no_json() {
        let spec = Spec::compile(ROUTES).expect("a spec");
        let broken = format!(r#"[{HEADER}, {{ "type": "stop", "more": [1], "x": }}]"#);
        assert!(core_problems(&spec, broken.as_bytes()).is_err());
        assert!(Records::parse(&spec, broken.as_bytes()).is_err());
        let repeated = format!(
            r#"[{HEADER}, {{ "type": "stop", "more": [1], "more": 1 }}, {{ "type": "route", "starts": [1] }}]"#
        );
        let refused = r#"Document text: duplicate member "more""#;
        assert!(
            matches!(core_problems(&spec, repeated.as_bytes()), Err(Fail::Text(message)) if message == refused)
        );
        assert!(
            matches!(Records::parse(&spec, repeated.as_bytes()), Err(Fail::Text(message)) if message == refused)
        );
    }

    #[test]
    fn reads_a_valid_document_as_valid() {
        let doc =
            format!(r#"[{HEADER}, {{ "type": "stop" }}, {{ "type": "route", "starts": [1] }}]"#);
        assert_eq!(problems(&doc), []);
    }

    #[test]
    fn reports_cycles_and_equal_records() {
        let doc = format!(
            r#"[{HEADER}, {{ "type": "stop", "next": [1] }}, {{ "type": "stop", "next": [2] }},
                {{ "type": "route", "starts": [1, 2] }}]"#
        );
        assert_eq!(
            problems(&doc),
            [
                found(
                    "R9",
                    1,
                    "a cycle of 1 records passes through none of the edges a cycle may pass through"
                ),
                found(
                    "R9",
                    2,
                    "a cycle of 1 records passes through none of the edges a cycle may pass through"
                ),
                found("R9", 1, "next names the later record 1"),
                found("R9", 2, "next names the later record 2"),
                found("R7", 2, "equal to record 1"),
            ]
        );
    }
}
