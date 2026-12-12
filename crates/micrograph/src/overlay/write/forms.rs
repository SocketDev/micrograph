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

pub fn digits(number: u64) -> u64 {
    u64::from(number.checked_ilog10().unwrap_or(0)) + 1
}

/// The form §8 Choosing a form gives `n` subjects, `s` values, each claim
/// counted, `k` distinct values and `r` runs, `claimed` where a subject has
/// several claims: Entries, or the other form's index and estimate.
pub enum Estimate {
    Entries,
    Smallest(usize, u64),
}

pub fn estimate(n: u64, s: u64, k: u64, r: u64, claimed: bool) -> Estimate {
    if 3 * k > s {
        return Estimate::Entries;
    }
    let column = width_of(k as usize + 1) as u64;
    let sparse = width_of(k as usize) as u64;
    let sizes = [
        n * column,
        r * (column + digits(n / r) + 1),
        s * (sparse + digits(n / s) + 1),
    ];
    let smallest = match claimed {
        true => 2,
        false => (0..sizes.len())
            .min_by_key(|&at| sizes[at])
            .expect("three sizes"),
    };
    Estimate::Smallest(smallest, sizes[smallest])
}

fn symbols_of(indices: impl Iterator<Item = usize>, symbols: usize) -> String {
    let width = width_of(symbols);
    let mut out = String::with_capacity(indices.size_hint().0 * width);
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

// Each value stated with its gap (§8 Forms), a subject's later claims after its value.
fn stated<V: Copy>(
    subjects: impl Iterator<Item = Option<V>>,
    claims: &[(usize, V)],
    mut each: impl FnMut(u64, V),
) {
    let mut later = claims.iter().peekable();
    let mut previous: Option<usize> = None;
    for (position, subject) in subjects.enumerate() {
        let Some(value) = subject else { continue };
        each(
            previous.map_or(position, |previous| position - previous) as u64,
            value,
        );
        previous = Some(position);
        while let Some(&(_, claim)) = later.next_if(|(at, _)| *at == position) {
            each(0, claim);
        }
    }
}

/// The form a writer chooses for subjects' values (§8 Choosing a form), none
/// when no subject has one; `claims` are the later claims of subjects with
/// several (§8 Claims), by position, each after the subject's value and its
/// claims before it; `order` compares values by their canonical JSON.
/// Counts first, so it builds only the form it chooses.
pub fn lay_out<V: Copy + Eq + std::hash::Hash>(
    subjects: impl Iterator<Item = Option<V>> + Clone,
    claims: &[(usize, V)],
    order: impl Fn(&V, &V) -> Ordering,
) -> Option<Form<V>> {
    let mut n = 0;
    let mut listed: HashMap<V, u32> = HashMap::default();
    let mut distinct: Vec<V> = Vec::new();
    let (mut s, mut r) = (0, 0);
    let mut last: Option<Option<V>> = None;
    for subject in subjects.clone() {
        n += 1;
        if last != Some(subject) {
            r += 1;
            last = Some(subject);
            if let Some(value) = subject {
                listed.entry(value).or_insert_with(|| {
                    distinct.push(value);
                    distinct.len() as u32 - 1
                });
            }
        }
        s += usize::from(subject.is_some());
    }
    for &(_, value) in claims {
        listed.entry(value).or_insert_with(|| {
            distinct.push(value);
            distinct.len() as u32 - 1
        });
    }
    s += claims.len();
    let claimed = !claims.is_empty();
    let k = distinct.len();
    if s == 0 {
        return None;
    }
    let estimated = estimate(n as u64, s as u64, k as u64, r as u64, claimed);
    let Estimate::Smallest(smallest, _) = estimated else {
        let gaps = s != n || claimed;
        let mut at = Vec::with_capacity(if gaps { s } else { 0 });
        let mut entries = Vec::with_capacity(s);
        stated(subjects, claims, |gap, value| {
            if gaps {
                at.push(gap);
            }
            entries.push(value);
        });
        let at = gaps.then_some(at);
        return Some(Form::Entries { at, entries });
    };
    let mut sorted: Vec<usize> = (0..k).collect();
    sorted.sort_by(|&x, &y| order(&distinct[x], &distinct[y]));
    let mut rank = vec![0; k];
    for (at, &first) in sorted.iter().enumerate() {
        rank[first] = at;
    }
    let mut known: Option<(V, usize)> = None;
    let mut ranked = |value: &V| match known {
        Some((last, symbol)) if last == *value => symbol,
        _ => {
            let symbol = rank[listed[value] as usize];
            known = Some((*value, symbol));
            symbol
        }
    };
    let mut symbol = |subject: Option<V>| subject.map_or(k, |value| ranked(&value));
    let values = sorted.iter().map(|&at| distinct[at]).collect();
    Some(match smallest {
        0 => Form::Column {
            values,
            column: symbols_of(subjects.map(&mut symbol), k + 1),
            lengths: None,
        },
        1 => {
            let mut runs: Vec<Option<V>> = Vec::with_capacity(r);
            let mut lengths: Vec<u64> = Vec::with_capacity(r);
            for subject in subjects {
                if runs.last() == Some(&subject) {
                    *lengths.last_mut().expect("a run has a length") += 1;
                } else {
                    runs.push(subject);
                    lengths.push(1);
                }
            }
            Form::Column {
                values,
                column: symbols_of(runs.into_iter().map(&mut symbol), k + 1),
                lengths: Some(lengths),
            }
        }
        _ => {
            let mut at = Vec::with_capacity(s);
            let mut symbols = Vec::with_capacity(s);
            stated(subjects, claims, |gap, value| {
                at.push(gap);
                symbols.push(ranked(&value));
            });
            Form::Sparse {
                values,
                at,
                column: symbols_of(symbols.into_iter(), k),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laid_out<'a>(subjects: &[Option<&'a str>]) -> Option<Form<&'a str>> {
        lay_out(subjects.iter().copied(), &[], |x, y| x.cmp(y))
    }

    #[test]
    fn writes_a_subjects_later_claims_at_a_gap_of_0() {
        let order = |x: &&str, y: &&str| x.cmp(y);
        assert_eq!(
            lay_out([None, Some("a"), Some("c")].into_iter(), &[(1, "b")], order),
            Some(Form::Entries {
                at: Some(vec![1, 0, 1]),
                entries: vec!["a", "b", "c"],
            })
        );
        assert_eq!(
            lay_out([Some("a"), Some("b")].into_iter(), &[(0, "b")], order),
            Some(Form::Entries {
                at: Some(vec![0, 0, 1]),
                entries: vec!["a", "b", "b"],
            })
        );
        let subjects = (0..12).map(|at| Some(if at % 2 == 0 { "t" } else { "f" }));
        assert_eq!(
            lay_out(subjects, &[(3, "t")], order),
            Some(Form::Sparse {
                values: vec!["f", "t"],
                at: vec![0, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1],
                column: "1010110101010".into(),
            })
        );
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
    fn writes_entries_without_positions_where_every_subject_has_one() {
        assert_eq!(
            laid_out(&[Some("a"), Some("b"), Some("c")]),
            Some(Form::Entries {
                at: None,
                entries: vec!["a", "b", "c"],
            })
        );
    }

    #[test]
    fn writes_a_symbol_per_subject_where_values_change_often() {
        let subjects: Vec<_> = (0..12)
            .map(|at| (at % 3 != 2).then_some(if at % 2 == 0 { "t" } else { "f" }))
            .collect();
        assert_eq!(
            laid_out(&subjects),
            Some(Form::Column {
                values: vec!["f", "t"],
                column: "102012102012".into(),
                lengths: None,
            })
        );
    }

    #[test]
    fn writes_positions_and_a_symbol_per_stated_subject_where_few_have_one() {
        let subjects: Vec<_> = (0..100)
            .map(|at| (at % 10 == 0).then_some(if at % 20 == 0 { "t" } else { "f" }))
            .collect();
        assert_eq!(
            laid_out(&subjects),
            Some(Form::Sparse {
                values: vec!["f", "t"],
                at: vec![0, 10, 10, 10, 10, 10, 10, 10, 10, 10],
                column: "1010101010".into(),
            })
        );
    }

    #[test]
    fn writes_symbols_two_wide_from_62_values() {
        let names: Vec<String> = (0..100).map(|at| format!("{at:03}")).collect();
        let subjects: Vec<_> = (0..400).map(|at| Some(names[at % 100].as_str())).collect();
        let Some(Form::Column { values, column, .. }) = laid_out(&subjects) else {
            panic!("a column");
        };
        assert_eq!(values, names);
        assert_eq!(column.len(), 800);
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
