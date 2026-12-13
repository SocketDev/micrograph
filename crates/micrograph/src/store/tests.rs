use std::sync::{Arc, LazyLock};

use super::Store;
use crate::build::Builder;
use crate::graph::problems::core_problems;
use crate::spec::Spec;
use crate::testing::Random;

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
        let text: Vec<u16> = self.text.encode_utf16().collect();
        store.commit(&self.inputs, &text).expect("committed");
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
        let orders = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        for [first, second, third] in orders {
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
