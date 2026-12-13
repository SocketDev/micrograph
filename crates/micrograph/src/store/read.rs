use std::sync::Arc;

use super::{Numbering, Store};
use crate::graph::cycles::{first_forbidden_cycle, forbidden_cycle_detail};
use crate::graph::layout::Layout;
use crate::graph::nodes::{Alike, copy_rows, list_break, node_breaks};
use crate::graph::records::{Records, read_records};
use crate::graph::unknown::{Unknown, UnknownParts};
use crate::graph::within::reached_within_breaks;
use crate::spec::{NodeRule, Spec};
use crate::work::{Done, Fail, error};

fn refusal(rule: &str, message: String) -> Fail {
    Fail::Record {
        rule: rule.to_string(),
        message,
    }
}

fn node_refused(spec: &Spec, layout: &Layout, node: i32, rule: &str, detail: &str) -> Fail {
    let named = layout.named(spec, node as usize);
    refusal(rule, format!("{rule}: {detail} ({named})"))
}

/// The first node rule a node breaks, each node in turn, as a load checks
/// them: those a builder checks, then the lists, then the rest.
pub(super) fn node_refusal(spec: &Spec, records: &Records, layout: &Layout) -> Option<Fail> {
    for node in 0..records.size as i32 {
        let first = |builder: bool| {
            node_breaks(spec, records, node, Alike::Merge)
                .find(|rule| rule.builder == builder)
                .map(|rule| (rule.rule.clone(), rule.detail.clone()))
        };
        let lists =
            || list_break(spec, records, node).map(|detail| (spec.rules.lists.clone(), detail));
        if let Some((rule, detail)) = first(true).or_else(lists).or_else(|| first(false)) {
            return Some(node_refused(spec, layout, node, &rule, &detail));
        }
    }
    None
}

/// As a merge checks nodes: the first node rule a node breaks that a builder
/// trusts its host for (§4); else, by each node rule broken, the first such
/// node, named.
fn merge_refusal(
    spec: &Spec,
    records: &Records,
    layout: &Layout,
) -> Result<Vec<(String, String)>, Fail> {
    let mut breaking: Vec<(String, String)> = Vec::new();
    for node in 0..records.size as i32 {
        for broken in node_breaks(spec, records, node, Alike::Merge) {
            let NodeRule {
                rule,
                detail,
                builder,
                ..
            } = broken;
            if !builder {
                return Err(node_refused(spec, layout, node, rule, detail));
            }
            if !breaking.iter().any(|(first, _)| first == rule) {
                breaking.push((rule.clone(), layout.named(spec, node as usize)));
            }
        }
    }
    Ok(breaking)
}

/// The first module dependency a workspace reaches whose member it does not list.
pub(super) fn within_refusal(spec: &Spec, records: &Records, layout: &Layout) -> Option<Fail> {
    let within = spec.reached_within.as_ref()?;
    let of_kind = |kind: i32| -> Vec<i32> {
        (0..records.size as i32)
            .filter(|&node| records.kind_of(node) == kind)
            .collect()
    };
    let dependencies = of_kind(within.kind);
    if !dependencies
        .iter()
        .any(|&node| within.leads(records.form_of(node)))
    {
        return None;
    }
    let breaks = reached_within_breaks(
        within,
        records,
        &dependencies,
        &of_kind(within.scope),
        Some(1),
    );
    let &(workspace, member) = breaks.first()?;
    let scope = &spec.kinds[within.scope as usize];
    let node = &spec.kinds[within.kind as usize];
    let listed = &scope.forms[scope.default_form].slots[within.within].name;
    let rule = &within.rule;
    Some(refusal(
        rule,
        format!(
            "{rule}: {} reaches a {} on {}, which is none of its {listed}",
            layout.named(spec, workspace as usize),
            node.name,
            layout.named(spec, member as usize)
        ),
    ))
}

/// The first record of a cycle that passes through no edge a cycle may pass through.
fn cycle_refusal(spec: &Spec, records: &Records, layout: &Layout) -> Option<Fail> {
    let all = |target: i32| Some(target as usize);
    let (first, count) = first_forbidden_cycle(spec, records, 0..records.size as i32, all)?;
    let detail = forbidden_cycle_detail(count);
    let rule = &spec.cycles.rule;
    Some(node_refused(spec, layout, first as i32, rule, &detail))
}

/// A document's records that passed the checks `add_document` makes, and,
/// by each node rule a record breaks, the first such record, named.
pub struct ReadDocument {
    records: Records,
    breaking: Vec<(String, String)>,
}

impl Store {
    /// Into an empty store, takes a document; the numbering is the
    /// document's own (§3). Text given by value is freed once its records
    /// are read, before the checks.
    pub fn load(&mut self, json: impl AsRef<[u8]>) -> Done<Arc<Numbering>> {
        if self.size() > 0 {
            return error("Only an empty store loads a written document");
        }
        self.atomically(|store| store.load_into(json))
    }

    fn load_into(&mut self, json: impl AsRef<[u8]>) -> Done<Arc<Numbering>> {
        let spec = self.builder.shared_spec().clone();
        let layout = self.builder.read_document(json.as_ref())?;
        drop(json);
        self.builder.unindex();
        let records = self.records();
        if let Some(fail) = node_refusal(&spec, records, &layout) {
            return Err(fail);
        }
        if let Some(fail) = within_refusal(&spec, records, &layout) {
            return Err(fail);
        }
        if let Some(fail) = cycle_refusal(&spec, records, &layout) {
            return Err(fail);
        }
        let numbering = Arc::new(Numbering::in_blocks(&spec, &layout.counts));
        self.builder.scan_cycles_later();
        self.unknown = layout.unknown;
        self.builder.shrink_to_fit();
        self.builder.touched = false;
        self.numbered = Some(numbering.clone());
        self.read = Some(numbering.clone());
        Ok(numbering)
    }

    /// Unlike `load`, takes each block's records in any order, merging them
    /// with what the store holds. Refuses a document holding node blocks or
    /// members the spec does not know (E8), unless `drop_unknown`: then it
    /// takes the document without them and gives what it dropped.
    pub fn add_document(&mut self, json: &[u8], drop_unknown: bool) -> Done<UnknownParts> {
        let (read, dropped) = Store::read_document(self.spec(), json, drop_unknown)?;
        self.add_read(read)?;
        Ok(dropped)
    }

    /// A document's records as `add_document` takes them, read apart from
    /// any store, and what of it `drop_unknown` dropped.
    pub fn read_document(
        spec: &Spec,
        json: &[u8],
        drop_unknown: bool,
    ) -> Done<(ReadDocument, UnknownParts)> {
        let mut records = Records::default();
        let layout = read_records(spec, json, &mut records, true, |_, _| None)?;
        let breaking = merge_refusal(spec, &records, &layout)?;
        if let Some(fail) = within_refusal(spec, &records, &layout) {
            return Err(fail);
        }
        if let Some(fail) = cycle_refusal(spec, &records, &layout) {
            return Err(fail);
        }
        let dropped = layout.unknown;
        if dropped.is_empty() {
            return Ok((ReadDocument { records, breaking }, dropped));
        }
        if !drop_unknown && let Some(fail) = dropped.refusal(&spec.rules.unknown) {
            return Err(fail);
        }
        if !dropped
            .parts()
            .iter()
            .any(|part| matches!(part, Unknown::Member { .. }))
        {
            return Ok((ReadDocument { records, breaking }, dropped));
        }
        let nodes: Vec<i32> = (0..records.size as i32).collect();
        let known = copy_rows(
            spec,
            &records,
            &nodes,
            |rows, text| rows.intern(text),
            |target| target,
        )?;
        Ok((
            ReadDocument {
                records: known,
                breaking,
            },
            dropped,
        ))
    }

    /// Adds what `read_document` read; a node rule refusal names the first
    /// record that breaks the rule as read.
    pub fn add_read(
        &mut self,
        ReadDocument {
            mut records,
            breaking,
        }: ReadDocument,
    ) -> Done<()> {
        self.atomically(|store| {
            records.rebase(|text| store.intern(text), |position| !position)?;
            store.commit_records(&records)
        })
        .map_err(|fail| {
            let Fail::Record { rule, message } = fail else {
                return fail;
            };
            let message = match breaking.iter().find(|(first, _)| *first == rule) {
                Some((_, named)) => format!("{message} ({named})"),
                None => message,
            };
            Fail::Record { rule, message }
        })?;
        Ok(())
    }
}
