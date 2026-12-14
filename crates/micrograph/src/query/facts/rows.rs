use std::cmp::Ordering;

use crate::query::node::SetOperation;
use crate::util::bytes::HeapBytes;
use crate::util::hybrid::HybridSet;
use crate::work::{Done, Ticket, Work};

/// A set of rows of terms, each column a number per term, ascending column by column.
/// Held factorised where it can be: each prefix once, with the set of last terms it takes.
pub struct Rows {
    pub width: usize,
    /// Every row's numbers in turn; with `tails`, every prefix's (all but the last column).
    pub data: Vec<u32>,
    pub tails: Option<Vec<HybridSet>>,
    pub held: Ticket,
}

impl Rows {
    pub fn empty(width: usize, work: &Work) -> Rows {
        Rows {
            width,
            data: Vec::new(),
            tails: None,
            held: work.ticket(),
        }
    }

    pub fn prefixes(&self) -> usize {
        let width = match self.tails {
            Some(_) => self.width - 1,
            None => self.width,
        };
        match width {
            0 => usize::from(self.tails.as_ref().is_some_and(|tails| !tails.is_empty())),
            _ => self.data.len() / width,
        }
    }

    pub fn len(&self) -> usize {
        match &self.tails {
            Some(tails) => tails.iter().map(|tail| tail.len() as usize).sum(),
            None if self.width == 0 => usize::from(!self.data.is_empty()),
            None => self.data.len() / self.width,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every row in order, through `visit`.
    pub fn each(&self, work: &mut Work, visit: &mut dyn FnMut(&[u32]) -> Done<()>) -> Done<()> {
        match &self.tails {
            None => {
                if self.width == 0 {
                    if !self.data.is_empty() {
                        visit(&[])?;
                    }
                    return Ok(());
                }
                for row in self.data.chunks(self.width) {
                    work.one()?;
                    visit(row)?;
                }
            }
            Some(tails) => {
                let prefix = self.width - 1;
                let mut row = vec![0u32; self.width];
                for (at, tail) in tails.iter().enumerate() {
                    row[..prefix].copy_from_slice(&self.data[at * prefix..(at + 1) * prefix]);
                    for last in tail.iter() {
                        work.one()?;
                        row[prefix] = last;
                        visit(&row)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The rows flat, each prefix's set listed.
    pub fn flat(&self, work: &mut Work) -> Done<Rows> {
        if self.tails.is_none() {
            let mut held = work.ticket();
            held.add(self.data.heap_bytes())?;
            return Ok(Rows {
                width: self.width,
                data: self.data.clone(),
                tails: None,
                held,
            });
        }
        let mut held = work.ticket();
        let mut data = Vec::new();
        held.add(self.len() * self.width * size_of::<u32>())?;
        data.reserve(self.len() * self.width);
        self.each(work, &mut |row| {
            data.extend_from_slice(row);
            Ok(())
        })?;
        Ok(Rows {
            width: self.width,
            data,
            tails: None,
            held,
        })
    }

    /// The one-column rows as a set below `below`.
    pub fn set(&self, below: u32, work: &mut Work) -> Done<HybridSet> {
        match &self.tails {
            Some(tails) if self.width == 1 => match tails.first() {
                Some(tail) => Ok(tail.clone()),
                None => HybridSet::below([], below, work),
            },
            _ => {
                work.steps(self.data.len())?;
                HybridSet::below(self.data.iter().copied(), below, work)
            }
        }
    }

    pub fn column(&self, at: usize, work: &mut Work) -> Done<Vec<u32>> {
        let mut found = Vec::new();
        self.each(work, &mut |row| {
            found.push(row[at]);
            Ok(())
        })?;
        found.sort_unstable();
        found.dedup();
        Ok(found)
    }
}

/// Sorts flat rows of `width` and drops repeats.
pub fn sort_rows(
    width: usize,
    data: &mut Vec<u32>,
    held: &mut Ticket,
    work: &mut Work,
) -> Done<()> {
    if width == 0 {
        data.truncate(0);
        return Ok(());
    }
    let count = data.len() / width;
    if count < 2 {
        return Ok(());
    }
    work.steps(count * (usize::BITS - count.leading_zeros()) as usize)?;
    held.add(count * size_of::<u32>() + data.len() * size_of::<u32>())?;
    let mut order: Vec<u32> = (0..count as u32).collect();
    let row = |at: u32| &data[at as usize * width..(at as usize + 1) * width];
    order.sort_unstable_by(|&x, &y| row(x).cmp(row(y)));
    let mut sorted = Vec::with_capacity(data.len());
    for &at in &order {
        let next = row(at);
        if sorted.len() >= width && &sorted[sorted.len() - width..] == next {
            continue;
        }
        sorted.extend_from_slice(next);
    }
    drop(order);
    *data = sorted;
    held.release(count * size_of::<u32>() + data.capacity().saturating_sub(data.len()) * 4);
    Ok(())
}

/// Prefixes sorted, and the tails of equal prefixes united.
pub fn sort_tails(
    width: usize,
    data: Vec<u32>,
    tails: Vec<HybridSet>,
    work: &mut Work,
) -> Done<(Vec<u32>, Vec<HybridSet>)> {
    let prefix = width - 1;
    let count = tails.len();
    let mut order: Vec<usize> = (0..count).collect();
    work.steps(count + 1)?;
    let key = |at: usize| &data[at * prefix..(at + 1) * prefix];
    order.sort_by(|&x, &y| key(x).cmp(key(y)));
    let mut kept: Vec<u32> = Vec::with_capacity(data.len());
    let mut united: Vec<HybridSet> = Vec::with_capacity(count);
    for at in order {
        let same = !united.is_empty() && (prefix == 0 || &kept[kept.len() - prefix..] == key(at));
        if same {
            let last = united.last_mut().expect("a tail");
            *last = last.union(&tails[at], work)?;
        } else {
            kept.extend_from_slice(key(at));
            united.push(tails[at].clone());
        }
    }
    let (data, tails): (Vec<u32>, Vec<HybridSet>) = match prefix {
        0 => (kept, united),
        _ => {
            let mut data = Vec::with_capacity(kept.len());
            let mut tails = Vec::with_capacity(united.len());
            for (at, tail) in united.into_iter().enumerate() {
                if !tail.is_empty() {
                    data.extend_from_slice(&kept[at * prefix..(at + 1) * prefix]);
                    tails.push(tail);
                }
            }
            (data, tails)
        }
    };
    Ok((data, tails))
}

fn compare(x: &[u32], y: &[u32]) -> Ordering {
    x.cmp(y)
}

/// ∪, ∩ or − of two sets of rows of one shape.
pub fn set_operation(
    operation: SetOperation,
    left: &Rows,
    right: &Rows,
    below: u32,
    work: &mut Work,
) -> Done<Rows> {
    let width = left.width;
    if let (Some(x), Some(y)) = (&left.tails, &right.tails) {
        return tails_operation(operation, left, x, right, y, below, work);
    }
    let left = left.flat(work)?;
    let right = right.flat(work)?;
    let mut held = work.ticket();
    let mut data = Vec::new();
    if width == 0 {
        let (x, y) = (!left.data.is_empty(), !right.data.is_empty());
        let kept = match operation {
            SetOperation::Union => x || y,
            SetOperation::Intersect => x && y,
            SetOperation::Except => x && !y,
        };
        if kept {
            data.push(0);
        }
        return Ok(Rows {
            width,
            data,
            tails: None,
            held,
        });
    }
    let (mut x, mut y) = (
        left.data.chunks(width).peekable(),
        right.data.chunks(width).peekable(),
    );
    loop {
        work.one()?;
        let next = match (x.peek(), y.peek()) {
            (None, None) => break,
            (Some(_), None) => (true, false),
            (None, Some(_)) => (false, true),
            (Some(a), Some(b)) => match compare(a, b) {
                Ordering::Less => (true, false),
                Ordering::Greater => (false, true),
                Ordering::Equal => (true, true),
            },
        };
        let row = match next {
            (true, _) => x.peek().copied(),
            _ => y.peek().copied(),
        }
        .expect("a row");
        let kept = match operation {
            SetOperation::Union => true,
            SetOperation::Intersect => next == (true, true),
            SetOperation::Except => next == (true, false),
        };
        if kept {
            held.room(&mut data, width)?;
            data.extend_from_slice(row);
        }
        if next.0 {
            x.next();
        }
        if next.1 {
            y.next();
        }
    }
    Ok(Rows {
        width,
        data,
        tails: None,
        held,
    })
}

fn tails_operation(
    operation: SetOperation,
    left: &Rows,
    x: &[HybridSet],
    right: &Rows,
    y: &[HybridSet],
    below: u32,
    work: &mut Work,
) -> Done<Rows> {
    let prefix = left.width - 1;
    let key =
        |rows: &Rows, at: usize| -> Vec<u32> { rows.data[at * prefix..(at + 1) * prefix].to_vec() };
    let (mut i, mut j) = (0, 0);
    let mut data = Vec::new();
    let mut tails = Vec::new();
    let mut held = work.ticket();
    let empty = HybridSet::below([], below, work)?;
    while i < x.len() || j < y.len() {
        work.one()?;
        let order = match (i < x.len(), j < y.len()) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            _ => key(left, i).cmp(&key(right, j)),
        };
        let (row, a, b) = match order {
            Ordering::Less => (key(left, i), &x[i], &empty),
            Ordering::Greater => (key(right, j), &empty, &y[j]),
            Ordering::Equal => (key(left, i), &x[i], &y[j]),
        };
        let tail = match operation {
            SetOperation::Union => a.union(b, work)?,
            SetOperation::Intersect => a.intersect(b, work)?,
            SetOperation::Except => a.except(b, work)?,
        };
        if !tail.is_empty() {
            held.room(&mut data, prefix)?;
            data.extend_from_slice(&row);
            held.add(tail.heap_bytes())?;
            tails.push(tail);
        }
        if order != Ordering::Greater {
            i += 1;
        }
        if order != Ordering::Less {
            j += 1;
        }
    }
    Ok(Rows {
        width: left.width,
        data,
        tails: Some(tails),
        held,
    })
}
