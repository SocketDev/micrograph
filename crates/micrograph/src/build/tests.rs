use std::sync::Arc;

use super::{Builder, Row};
use crate::spec::Spec;
use crate::testing::ROUTES;
use crate::work::Fail;

const STOP: usize = 0;
const DETOUR: usize = 1;
const ROUTE: usize = 2;

fn builder() -> Builder {
    Builder::new(Arc::new(Spec::compile(ROUTES).expect("a spec")))
}

fn atlas_builder() -> Builder {
    let atlas = include_str!("../../../../corpus/specs/atlas.json");
    Builder::new(Arc::new(Spec::compile(atlas).expect("a spec")))
}

fn stop(next: &[i32]) -> Row {
    Row {
        kind: STOP,
        form: 0,
        strings: vec![],
        lists: vec![next.to_vec()],
    }
}

fn route(starts: &[i32], detours: &[i32]) -> Row {
    Row {
        kind: ROUTE,
        form: 0,
        strings: vec![],
        lists: vec![starts.to_vec(), detours.to_vec()],
    }
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn message(fail: Fail) -> String {
    match fail {
        Fail::Error(message) | Fail::Record { message, .. } => message,
        _ => String::from("another failure"),
    }
}

fn wire(rows: &[Row]) -> Vec<i32> {
    let mut wire = Vec::new();
    for row in rows {
        assert!(row.strings.is_empty());
        wire.extend([row.kind as i32, row.form as i32]);
        for list in &row.lists {
            wire.push(list.len() as i32);
            wire.extend(list);
        }
    }
    wire
}

fn commit(builder: &mut Builder, rows: &[Row]) -> Result<Vec<i32>, String> {
    builder.commit(&wire(rows), &[]).map_err(message)
}

fn add(builder: &mut Builder, row: Row) -> i32 {
    commit(builder, &[row]).expect("added")[0]
}

#[test]
fn gives_an_alike_node_once_with_its_lists_in_canonical_order() {
    let mut builder = builder();
    let end = add(&mut builder, stop(&[]));
    assert_eq!(add(&mut builder, stop(&[])), end);
    let next = add(&mut builder, stop(&[end]));
    let route = add(&mut builder, route(&[next, end, next], &[]));
    assert_eq!(builder.records().list(route, 0), [next, end]);
    assert_eq!(add(&mut builder, self::route(&[next, end], &[])), route);
    assert_eq!(builder.size(), 3);
}

#[test]
fn refuses_targets_of_no_node_or_another_kind() {
    let mut builder = builder();
    let end = add(&mut builder, stop(&[]));
    let route = add(&mut builder, route(&[end], &[]));
    let refused = |builder: &mut Builder, row| commit(builder, &[row]).unwrap_err();
    assert_eq!(
        refused(&mut builder, stop(&[7])),
        "stop next names no node 7"
    );
    assert_eq!(
        refused(&mut builder, stop(&[route])),
        "stop next names a route"
    );
    let detour = Row {
        kind: DETOUR,
        form: 0,
        strings: vec![],
        lists: vec![vec![end], vec![]],
    };
    assert_eq!(refused(&mut builder, detour), "detour has no take");
    assert_eq!(builder.size(), 2);
}

#[test]
fn interns_a_cycle_by_its_classes_and_finds_it_again() {
    let mut builder = builder();
    let nodes = commit(&mut builder, &[stop(&[!1]), stop(&[!0])]).expect("committed");
    assert_eq!(nodes[0], nodes[1]);
    assert_eq!(builder.records().list(nodes[0], 0), [nodes[0]]);
    let again = [stop(&[!1]), stop(&[!2]), stop(&[!0])];
    assert_eq!(
        commit(&mut builder, &again).expect("committed"),
        [nodes[0]; 3]
    );
    assert_eq!(builder.size(), 1);
}

#[test]
fn finds_a_cycle_alike_to_the_stored_one_it_points_into() {
    let mut builder = builder();
    let ring = add(&mut builder, stop(&[!0]));
    assert_eq!(add(&mut builder, stop(&[!0, ring])), ring);
    let longer = [stop(&[!1]), stop(&[!0, ring])];
    assert_eq!(commit(&mut builder, &longer).expect("committed"), [ring; 2]);
    assert_eq!(builder.size(), 1);
}

#[test]
fn commits_rows_after_what_they_name() {
    let mut builder = builder();
    let rows = [route(&[!2], &[]), stop(&[]), stop(&[!1])];
    let nodes = commit(&mut builder, &rows).expect("committed");
    assert_eq!(builder.records().list(nodes[0], 0), [nodes[2]]);
    assert_eq!(builder.records().list(nodes[2], 0), [nodes[1]]);
}

#[test]
fn refuses_a_row_of_another_kind_or_past_the_batch() {
    let mut builder = builder();
    assert_eq!(
        commit(&mut builder, &[stop(&[]), route(&[], &[!0])]).unwrap_err(),
        "route detours names a stop"
    );
    assert_eq!(
        commit(&mut builder, &[stop(&[!1])]).unwrap_err(),
        "stop next names no row 1"
    );
    assert_eq!(builder.size(), 0);
}

#[test]
fn reads_rows_with_their_strings_in_utf16_units() {
    let mut builder = atlas_builder();
    let codes = ["A", "Ø", "\u{1F30D}", "", "Ø"];
    let text: Vec<u16> = codes.concat().encode_utf16().collect();
    let rows: Vec<i32> = codes
        .iter()
        .flat_map(|code| [0, 0, code.encode_utf16().count() as i32])
        .collect();
    let nodes = builder.commit(&rows, &text).expect("nodes");
    assert_eq!(nodes[1], nodes[4]);
    assert_eq!(builder.size(), 4);
    for (code, &node) in codes.iter().zip(&nodes) {
        let symbol = builder.records().strings_of(node)[0].expect("a code");
        assert_eq!(builder.resolve(symbol), *code);
    }
}

#[test]
fn refuses_rows_their_form_or_text_does_not_hold() {
    let mut builder = atlas_builder();
    let place = builder.commit(&[0, 0, 1], &[65]).expect("a place")[0];
    let mut refused =
        |rows: &[i32], text: &[u16]| message(builder.commit(rows, text).expect_err("a refusal"));
    let earth: Vec<u16> = "\u{1F30D}".encode_utf16().collect();
    assert_eq!(refused(&[0, 0], &[]), "The rows end inside a row");
    assert_eq!(
        refused(&[0, 0, 2], &[65]),
        "The text does not hold the rows' strings"
    );
    assert_eq!(
        refused(&[0, 0, 1], &[65, 66]),
        "The text does not hold the rows' strings"
    );
    assert_eq!(refused(&[0, 0, -2], &[]), "A string has length -2");
    assert_eq!(refused(&[0, 0, -1], &[]), "place has no code");
    assert_eq!(refused(&[1, 0, -1], &[]), "A list has length -1");
    assert_eq!(
        refused(&[1, 2, 1, place, 1, place], &[]),
        "unmapped stop has no next"
    );
    assert_eq!(
        refused(&[0, 0, 1], &earth[..1]),
        "A string that has a lone surrogate is not I-JSON"
    );
    assert_eq!(
        refused(&[0, 0, 1], &[0xFFFF]),
        "A string that has noncharacter U+FFFF is not I-JSON"
    );
    assert_eq!(refused(&[9, 0], &[]), "No atlas kind 9");
}

#[test]
fn leaves_the_store_as_it_was_when_a_root_is_refused() {
    let mut builder = atlas_builder();
    let place = builder.commit(&[0, 0, 1], &units("P")).expect("a place")[0];
    let strings = builder.rows.string_count();
    let ring = [
        [0, 0, 1].as_slice(),
        &[1, 0, 1, !0, 1, !2],
        &[1, 0, 1, !0, 1, !1],
        &[3, 0, 1, 1, !1, 0],
        &[4, 0, 1, 1, !3],
        &[5, 0, 1, 1, !4],
    ]
    .concat();
    let refused = [ring.as_slice(), &[5, 0, 1, 0]].concat();
    assert_eq!(
        message(
            builder
                .commit(&refused, &units("QLRMN"))
                .expect_err("a map with no region")
        ),
        "A10: the map has no region"
    );
    assert_eq!(builder.size(), 1);
    assert_eq!(builder.rows.string_count(), strings);
    assert_eq!(builder.records().symbol_of("Q"), None);
    assert_eq!(
        builder.commit(&[0, 0, 1], &units("P")).expect("a place"),
        [place]
    );
    let mut fresh = atlas_builder();
    fresh.commit(&[0, 0, 1], &units("P")).expect("a place");
    let nodes = builder.commit(&ring, &units("QLRM")).expect("nodes");
    assert_eq!(nodes, fresh.commit(&ring, &units("QLRM")).expect("nodes"));
    assert_eq!(builder.size(), fresh.size());
    assert_eq!(builder.rows.string_count(), fresh.rows.string_count());
}

#[test]
fn reuses_the_nodes_of_a_refused_cycle_as_a_fresh_store_would() {
    let refused = [
        [0, 0, 1].as_slice(),
        &[1, 0, 1, !0, 1, !2],
        &[1, 0, 1, !0, 1, !1],
        &[5, 0, 1, 0],
    ]
    .concat();
    let fill = [0, 0, 1, 1, 2, 1, !0, 0];
    let run = |builder: &mut Builder| {
        let [place, stop] = builder.commit(&fill, &units("F")).expect("nodes")[..] else {
            panic!("two nodes");
        };
        let ring = [1, 0, 1, place, 2, !1, stop, 1, 0, 1, place, 1, !0];
        let nodes = builder.commit(&ring, &[]).expect("nodes");
        (place, stop, nodes, builder.size())
    };
    let mut builder = atlas_builder();
    builder
        .commit(&refused, &units("QM"))
        .expect_err("a map with no region");
    assert_eq!(run(&mut builder), run(&mut atlas_builder()));
}

fn detoured(on_cycle: bool, detours: &[i32]) -> (Vec<i32>, Vec<u16>) {
    let start = if on_cycle { !5 } else { !1 };
    let mut rows = [
        [0, 0, 1].as_slice(),
        &[1, 0, 1, !0, 0],
        &[1, 0, 1, !0, 1, !1],
        &[2, 0, 1, !1, 1, !2],
        &[3, 0, 1, 1, start, detours.len() as i32],
        detours,
    ]
    .concat();
    let mut text = String::from("PL");
    if on_cycle {
        rows.extend([1, 1, 1, !6, 0]);
        rows.extend([4, 0, 1, 1, !4]);
        text.push('R');
    }
    (rows, units(&text))
}

#[test]
fn reads_repeated_targets_once_on_and_off_cycles() {
    for on_cycle in [false, true] {
        let (rows, text) = detoured(on_cycle, &[!3]);
        let mut once = atlas_builder();
        let expected = once.commit(&rows, &text).expect("nodes");
        let (rows, text) = detoured(on_cycle, &[!3, !3]);
        let mut builder = atlas_builder();
        let nodes = builder.commit(&rows, &text).expect("nodes");
        assert_eq!(nodes, expected);
        assert_eq!(builder.size(), once.size());
        assert_eq!(builder.records().list(nodes[4], 1), [nodes[3]]);
    }
}
