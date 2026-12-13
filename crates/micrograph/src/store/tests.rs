use std::sync::{Arc, LazyLock};

use super::Store;
use crate::build::Builder;
use crate::graph::problems::core_problems;
use crate::spec::Spec;
use crate::testing::Random;
use crate::work::{Done, Fail};

const ATLAS: &str = include_str!("../../../../corpus/specs/atlas.json");

const PLACE: i32 = 0;
const STOP: i32 = 1;
const ROUTE: i32 = 3;
const REGION: i32 = 4;
const MAP: i32 = 5;

// One spec for every store, as a store adds only what a store of its own spec reached.
static SPEC: LazyLock<Arc<Spec>> =
    LazyLock::new(|| Arc::new(Spec::compile(ATLAS).expect("a spec")));

fn spec() -> Arc<Spec> {
    SPEC.clone()
}

// The atlas, but a cycle may pass only through `next`, so one through a region breaks A12.
static NEXT_CYCLES: LazyLock<Arc<Spec>> = LazyLock::new(|| {
    let mut atlas: serde_json::Value = serde_json::from_str(ATLAS).expect("json");
    let through = atlas["cycles"]["through"].as_array_mut().expect("a list");
    through.retain(|edge| edge["slot"] == "next");
    Arc::new(Spec::compile(&atlas.to_string()).expect("a spec"))
});

fn next_cycles() -> Arc<Spec> {
    NEXT_CYCLES.clone()
}

// Inputs as `Builder::commit` takes them, and their text.
#[derive(Clone, Default)]
struct Batch {
    inputs: Vec<i32>,
    text: String,
}

impl Batch {
    fn string(&mut self, text: &str) {
        self.inputs.push(text.encode_utf16().count() as i32);
        self.text.push_str(text);
    }

    fn list(&mut self, targets: &[i32]) {
        if targets.is_empty() {
            self.inputs.push(Builder::ABSENT);
            return;
        }
        self.inputs.push(targets.len() as i32);
        self.inputs.extend(targets);
    }

    fn commit(&self, store: &mut Store) {
        self.try_commit(store).expect("committed");
    }

    fn try_commit(&self, store: &mut Store) -> Done<Vec<i32>> {
        let text: Vec<u16> = self.text.encode_utf16().collect();
        store.commit(&self.inputs, &text)
    }
}

// Few names, so inputs share nodes and cycles; stops lead to regions and
// back through routes as well as to each other.
fn atlas_batch(random: &mut Random) -> Batch {
    let (places, stops) = (2, 2 + random.index(6));
    let (routes, regions) = (1 + random.index(2), 1 + random.index(2));
    let stop = |at: usize| !((places + at) as i32);
    let route = |at: usize| !((places + stops + at) as i32);
    let region = |at: usize| !((places + stops + routes + at) as i32);
    let mut batch = Batch::default();
    for _ in 0..places {
        batch.inputs.push(PLACE);
        batch.string(["P", "Q"][random.index(2)]);
    }
    for _ in 0..stops {
        batch.inputs.extend([STOP, Builder::ABSENT]);
        let next: Vec<i32> = (0..random.index(4))
            .map(|_| stop(random.index(stops)))
            .collect();
        if random.index(2) == 0 {
            batch.list(&[!(random.index(places) as i32)]);
            batch.list(&next);
            batch.list(&[]);
        } else {
            batch.list(&[]);
            batch.list(&next);
            batch.list(&[region(random.index(regions))]);
        }
    }
    for _ in 0..routes {
        batch.inputs.push(ROUTE);
        batch.string(["L", "M"][random.index(2)]);
        let starts: Vec<i32> = (0..1 + random.index(2))
            .map(|_| stop(random.index(stops)))
            .collect();
        batch.list(&starts);
        batch.list(&[]);
    }
    for _ in 0..regions {
        batch.inputs.push(REGION);
        batch.string(["R", "S"][random.index(2)]);
        let listed: Vec<i32> = (0..1 + random.index(2))
            .map(|_| route(random.index(routes)))
            .collect();
        batch.list(&listed);
    }
    batch.inputs.push(MAP);
    batch.string("A");
    batch.list(&[region(random.index(regions))]);
    batch
}

const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn document(store: &mut Store) -> String {
    store.document().expect("a document")
}

fn committed(batches: &[&Batch]) -> Store {
    committed_under(spec(), batches)
}

fn committed_under(spec: Arc<Spec>, batches: &[&Batch]) -> Store {
    let mut store = Store::new(spec);
    for batch in batches {
        batch.commit(&mut store);
    }
    store
}

fn composed(stores: &[&Store]) -> String {
    let mut composed = Store::new(stores[0].shared_spec().clone());
    for store in stores {
        let reached = store.reached(store.size(), false).expect("reached");
        composed.add_store(&reached).expect("added");
    }
    document(&mut composed)
}

#[test]
fn writes_one_document_whatever_the_order_inputs_with_cycles_arrive_in() {
    for seed in 1..=1000 {
        let mut random = Random(seed);
        let [a, b, c] = [(); 3].map(|_| atlas_batch(&mut random));
        let parts = [a, b, c].map(|batch| committed(&[&batch]));
        let expected = composed(&[&parts[0], &parts[1], &parts[2]]);
        let problems = core_problems(&spec(), &expected).expect("read");
        assert!(problems.is_empty(), "seed {seed}: {problems:?}");
        let mut parts = parts;
        let texts: Vec<String> = parts.iter_mut().map(document).collect();
        for [first, second, third] in ORDERS {
            let mut store = Store::new(spec());
            store.load(texts[first].as_bytes()).expect("loaded");
            store
                .add_document(texts[second].as_bytes(), false)
                .expect("added");
            let reached = parts[third]
                .reached(parts[third].size(), false)
                .expect("reached");
            store.add_store(&reached).expect("added");
            assert_eq!(document(&mut store), expected, "seed {seed}");
            let rest = [&parts[second], &parts[third]];
            let mut loaded = Store::new(spec());
            loaded.load(texts[first].as_bytes()).expect("loaded");
            for part in rest {
                let reached = part.reached(part.size(), false).expect("reached");
                loaded.add_store(&reached).expect("added");
            }
            assert_eq!(document(&mut loaded), expected, "seed {seed}");
            assert_eq!(
                composed(&[&parts[first], &parts[second], &parts[third]]),
                expected,
                "seed {seed}"
            );
        }
    }
}

#[test]
fn takes_a_cycle_alike_to_a_loaded_one_as_that_one() {
    let mut random = Random(7);
    let batch = atlas_batch(&mut random);
    let text = document(&mut committed(&[&batch]));
    let mut loaded = Store::new(spec());
    loaded.load(text.as_bytes()).expect("loaded");
    batch.commit(&mut loaded);
    let size = loaded.size();
    loaded.add_document(text.as_bytes(), false).expect("added");
    assert_eq!(loaded.size(), size);
    assert_eq!(document(&mut loaded), text);
}

// The atlas whose stops' `next` must always point back.
fn backward_atlas() -> Arc<Spec> {
    let mut json: serde_json::Value = serde_json::from_str(ATLAS).expect("json");
    json["references"]["forward"] = serde_json::json!([]);
    Arc::new(Spec::compile(&json.to_string()).expect("a spec"))
}

// Places A and B, a stop at each, the second stop at A leading to the
// first at B, so rank order alone puts it first, and the map above them.
fn two_stops() -> Batch {
    let mut batch = Batch::default();
    for code in ["A", "B"] {
        batch.inputs.push(PLACE);
        batch.string(code);
    }
    for (place, next) in [(1, &[][..]), (0, &[!2][..])] {
        batch.inputs.extend([STOP, Builder::ABSENT]);
        batch.list(&[!place]);
        batch.list(next);
        batch.list(&[]);
    }
    batch.inputs.push(ROUTE);
    batch.string("L");
    batch.list(&[!3]);
    batch.list(&[]);
    batch.inputs.push(REGION);
    batch.string("R");
    batch.list(&[!4]);
    batch.inputs.push(MAP);
    batch.string("M");
    batch.list(&[!5]);
    batch
}

#[test]
fn writes_references_within_a_block_back_whatever_their_rank() {
    for spec in [spec(), backward_atlas()] {
        let text = document(&mut committed_under(spec.clone(), &[&two_stops()]));
        let written: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(
            written["s"],
            serde_json::json!([{ "p": 1 }, { "n": [0], "p": 0 }])
        );
        assert_eq!(core_problems(&spec, &text).expect("read"), []);
    }
}

fn refused_rule(done: Done<impl Sized>) -> String {
    match done {
        Err(Fail::Record { rule, .. }) => rule,
        Err(fail) => panic!("refused as no record: {fail:?}"),
        Ok(_) => panic!("accepted"),
    }
}

fn breaks_a12(spec: &Spec, text: &str) -> bool {
    let problems = core_problems(spec, text).expect("read");
    problems.iter().any(|problem| problem.rule == "A12")
}

// A stop leads to a region whose route starts at it.
fn region_cycle() -> Batch {
    let mut batch = Batch::default();
    batch.inputs.extend([STOP, Builder::ABSENT]);
    batch.list(&[]);
    batch.list(&[]);
    batch.list(&[!1]);
    batch.inputs.push(REGION);
    batch.string("R");
    batch.list(&[!2]);
    batch.inputs.push(ROUTE);
    batch.string("L");
    batch.list(&[!0]);
    batch.list(&[]);
    batch.inputs.push(MAP);
    batch.string("A");
    batch.list(&[!1]);
    batch
}

#[test]
fn refuses_a_cycle_its_spec_forbids_on_every_add_path_and_stays_as_it_was() {
    let text = document(&mut committed(&[&region_cycle()]));
    assert!(!breaks_a12(&spec(), &text));
    assert!(breaks_a12(&next_cycles(), &text));
    let held = atlas_batch(&mut Random(3));
    let mut store = Store::new(next_cycles());
    let held_text = document(&mut committed(&[&held]));
    assert!(!breaks_a12(&next_cycles(), &held_text));
    held.commit(&mut store);
    let (size, before) = (store.size(), document(&mut store));

    let refused = |store: &mut Store, done: Done<()>| {
        assert_eq!(refused_rule(done), "A12");
        assert_eq!(store.size(), size);
        assert_eq!(document(store), before);
    };
    let committed_cycle = region_cycle().try_commit(&mut store).map(drop);
    refused(&mut store, committed_cycle);
    let added = store.add_document(text.as_bytes(), false).map(drop);
    refused(&mut store, added);

    let mut loaded = Store::new(next_cycles());
    assert_eq!(refused_rule(loaded.load(text.as_bytes())), "A12");
    assert_eq!(loaded.size(), 0);

    let other = atlas_batch(&mut Random(5));
    let mut unrefused = Store::new(next_cycles());
    held.commit(&mut unrefused);
    other.commit(&mut unrefused);
    other.commit(&mut store);
    assert_eq!(document(&mut store), document(&mut unrefused));
}

#[test]
fn names_the_rule_and_a_record_of_the_cycle() {
    let mut store = Store::new(next_cycles());
    let Err(Fail::Record { message, .. }) = region_cycle().try_commit(&mut store) else {
        panic!("not refused");
    };
    assert_eq!(
        message,
        "A12: a cycle of 3 records passes through none of the edges a cycle may pass through (stop input 0)"
    );
    let text = document(&mut committed(&[&region_cycle()]));
    let Err(Fail::Record { message, .. }) = store.load(text.as_bytes()) else {
        panic!("not refused");
    };
    assert!(
        message.starts_with("A12: a cycle of 3 records"),
        "{message}"
    );
}

fn taken_unless(refused: bool, done: Done<impl Sized>, seed: u64) {
    if refused {
        assert_eq!(refused_rule(done), "A12", "seed {seed}");
    } else {
        done.expect("taken");
    }
}

fn written(store: &mut Store) -> Option<String> {
    (store.size() > 0).then(|| document(store))
}

// Each input is refused alone or taken whatever came before it, by any path,
// and every store written in between holds no cycle the spec forbids.
#[test]
fn refuses_the_same_inputs_whatever_the_order_they_arrive_in() {
    let spec = next_cycles();
    let mut outcomes = [0; 2];
    for seed in 1..=300 {
        let mut random = Random(seed);
        let batches = [(); 3].map(|_| atlas_batch(&mut random));
        let texts = batches
            .clone()
            .map(|batch| document(&mut committed(&[&batch])));
        let text_refused = texts.clone().map(|text| breaks_a12(&spec, &text));
        let batch_refused = batches
            .clone()
            .map(|batch| batch.try_commit(&mut Store::new(spec.clone())).is_err());
        let reached = [0, 1, 2].map(|at| {
            let mut part = Store::new(spec.clone());
            let loaded = part.load(texts[at].as_bytes()).map(drop);
            taken_unless(text_refused[at], loaded, seed);
            (!text_refused[at]).then(|| part.reached(part.size(), false).expect("reached"))
        });
        for at in 0..3 {
            assert!(!text_refused[at] || batch_refused[at], "seed {seed}");
        }
        for refused in text_refused.iter().chain(&batch_refused) {
            outcomes[usize::from(*refused)] += 1;
        }
        let mut writes = Vec::new();
        for order in ORDERS {
            let (mut read, mut built) = (Store::new(spec.clone()), Store::new(spec.clone()));
            let mut composed = Store::new(spec.clone());
            for (step, &at) in order.iter().enumerate() {
                let bytes = texts[at].as_bytes();
                let done = match step {
                    0 => read.load(bytes).map(drop),
                    _ => read.add_document(bytes, false).map(drop),
                };
                taken_unless(text_refused[at], done, seed);
                let done = batches[at].try_commit(&mut built);
                taken_unless(batch_refused[at], done, seed);
                if let Some(reached) = &reached[at] {
                    composed.add_store(reached).expect("added");
                }
                for store in [&mut read, &mut built] {
                    if let Some(text) = written(store) {
                        assert!(!breaks_a12(&spec, &text), "seed {seed}");
                    }
                }
            }
            assert_eq!(written(&mut read), written(&mut composed), "seed {seed}");
            writes.push((written(&mut read), written(&mut built)));
        }
        assert!(
            writes.windows(2).all(|pair| pair[0] == pair[1]),
            "seed {seed}"
        );
    }
    assert!(outcomes.iter().all(|&count| count > 0), "{outcomes:?}");
}
