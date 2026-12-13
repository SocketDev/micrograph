use crate::overlay::json::{Id, Values};
use crate::util::js::compare_code_units;

/// Sorts `ids` by their canonical JSON (§6), written for this sort only.
pub fn sort(pool: &impl Values, ids: &mut [Id]) {
    if ids.len() < 2 {
        return;
    }
    let mut text = String::new();
    let mut keyed = Vec::with_capacity(ids.len());
    for &id in ids.iter() {
        let start = text.len();
        pool.write(id, &mut text);
        keyed.push((start, text.len(), id));
    }
    keyed.sort_by(|x, y| compare_code_units(&text[x.0..x.1], &text[y.0..y.1]));
    for (slot, (_, _, id)) in ids.iter_mut().zip(keyed) {
        *slot = id;
    }
}
