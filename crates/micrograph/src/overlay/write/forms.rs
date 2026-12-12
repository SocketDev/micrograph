use std::cmp::Ordering;

use crate::overlay::forms::width_of;
use crate::util::seeded::HashMap;

const DIGITS: &[u8; 62] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// A scoped record's form (§8 Forms), its values as given.
#[derive(Debug, PartialEq)]
pub enum Form<V> {
    Entries {
        at: Option<Vec<u64>>,
        entries: Vec<V>,
    },
    Column {
        values: Vec<V>,
        column: String,
        lengths: Option<Vec<u64>>,
    },
    Sparse {
        values: Vec<V>,
        at: Vec<u64>,
        column: String,
    },
}

fn decimal_digits(x: f64) -> usize {
    (x.floor() as u64).to_string().len()
}

fn symbols_of(indices: impl Iterator<Item = usize>, symbols: usize) -> String {
    let width = width_of(symbols);
    let mut out = String::new();
    let mut digits = vec![0u8; width];
    for mut index in indices {
        for digit in digits.iter_mut().rev() {
            *digit = DIGITS[index % 62];
            index /= 62;
        }
        out.extend(digits.iter().map(|&digit| char::from(digit)));
    }
    out
}

/// The form a writer chooses for subjects' values (§8 Choosing a form), none
/// when no subject has one; `order` compares values by their canonical JSON.
pub fn lay_out<V: Copy + Eq + std::hash::Hash>(
    subjects: &[Option<V>],
    order: impl Fn(&V, &V) -> Ordering,
) -> Option<Form<V>> {
    let n = subjects.len();
    let mut listed: HashMap<V, usize> = HashMap::default();
    let mut distinct: Vec<V> = Vec::new();
    let mut indices: Vec<Option<usize>> = Vec::with_capacity(n);
    let mut at: Vec<u64> = Vec::new();
    let mut stated: Vec<usize> = Vec::new();
    let mut runs: Vec<Option<usize>> = Vec::new();
    let mut lengths: Vec<u64> = Vec::new();
    let mut last: Option<usize> = None;
    for (position, subject) in subjects.iter().enumerate() {
        let index = subject.map(|value| {
            *listed.entry(value).or_insert_with(|| {
                distinct.push(value);
                distinct.len() - 1
            })
        });
        if let Some(index) = index {
            at.push(match last {
                None => position as u64,
                Some(last) => (position - last) as u64,
            });
            stated.push(index);
            last = Some(position);
        }
        indices.push(index);
        if runs.last() == Some(&index) {
            *lengths.last_mut().expect("a run has a length") += 1;
        } else {
            runs.push(index);
            lengths.push(1);
        }
    }
    let (s, k) = (stated.len(), distinct.len());
    if s == 0 {
        return None;
    }
    if 3 * k > s {
        let entries = stated.iter().map(|&index| distinct[index]).collect();
        let at = (s != n).then_some(at);
        return Some(Form::Entries { at, entries });
    }
    let r = runs.len();
    let column_width = width_of(k + 1);
    let sizes = [
        n * column_width,
        r * (column_width + decimal_digits(n as f64 / r as f64) + 1),
        s * (width_of(k) + decimal_digits(n as f64 / s as f64) + 1),
    ];
    let smallest = (0..sizes.len())
        .min_by_key(|&at| sizes[at])
        .expect("three sizes");
    let mut sorted: Vec<usize> = (0..k).collect();
    sorted.sort_by(|&x, &y| order(&distinct[x], &distinct[y]));
    let mut rank = vec![0; k];
    for (at, &first) in sorted.iter().enumerate() {
        rank[first] = at;
    }
    let symbol = |index: &Option<usize>| index.map_or(k, |index| rank[index]);
    let values = sorted.iter().map(|&at| distinct[at]).collect();
    Some(match smallest {
        0 => Form::Column {
            values,
            column: symbols_of(indices.iter().map(symbol), k + 1),
            lengths: None,
        },
        1 => Form::Column {
            values,
            column: symbols_of(runs.iter().map(symbol), k + 1),
            lengths: Some(lengths),
        },
        _ => Form::Sparse {
            values,
            at,
            column: symbols_of(stated.iter().map(|&index| rank[index]), k),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laid_out(subjects: &[Option<&'static str>]) -> Option<Form<&'static str>> {
        lay_out(subjects, |x, y| x.cmp(y))
    }

    #[test]
    fn writes_few_values_as_entries() {
        assert_eq!(
            laid_out(&[None, Some("a"), Some("b")]),
            Some(Form::Entries {
                at: Some(vec![1, 1]),
                entries: vec!["a", "b"],
            })
        );
        assert_eq!(laid_out(&[None, None]), None);
    }

    #[test]
    fn writes_runs_with_lengths() {
        let subjects: Vec<_> = (0..40)
            .map(|at| Some(if at < 20 { "b" } else { "a" }))
            .collect();
        assert_eq!(
            laid_out(&subjects),
            Some(Form::Column {
                values: vec!["a", "b"],
                column: "10".into(),
                lengths: Some(vec![20, 20]),
            })
        );
    }
}
