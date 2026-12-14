use std::cmp::Ordering;

use crate::query::node::SetOperation;
use crate::util::hybrid::HybridSet;
use crate::work::{Done, Ticket, Work};

/// A set of rows of terms, each column a number per term, ascending column by column.
/// Held factorised where it can be: each prefix once, with the set of last terms it takes.
pub struct Rows {
    pub width: usize,
    /// Every row's numbers in turn; with `tails`, every prefix's (all but the last column).
    pub data: Vec<u32>,
    pub tails: Option<Vec<HybridSet>>,
    pub _held: Ticket,
}

impl Rows {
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

    /// Flat rows held factorised: each prefix once, with the set of its last terms.
    fn grouped(&self, below: u32, work: &mut Work) -> Done<Rows> {
        let width = self.width;
        let prefix = width - 1;
        let count = self.data.len() / width;
        let key = |at: usize| &self.data[at * width..at * width + prefix];
        let mut held = work.ticket();
        let (mut data, mut tails) = (Vec::new(), Vec::new());
        let mut at = 0;
        while at < count {
            let mut end = at + 1;
            while end < count && key(end) == key(at) {
                end += 1;
            }
            work.steps(end - at)?;
            let last = (at..end).map(|row| self.data[row * width + prefix]);
            let tail = HybridSet::below(last, below, work)?;
            held.room(&mut data, prefix)?;
            data.extend_from_slice(key(at));
            held.room(&mut tails, 1)?;
            tails.push(tail);
            at = end;
        }
        Ok(Rows {
            width,
            data,
            tails: Some(tails),
            _held: held,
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

    /// A column's terms, ascending and distinct, with the ticket that counts them.
    pub fn column(&self, at: usize, work: &mut Work) -> Done<(Vec<u32>, Ticket)> {
        let mut held = work.ticket();
        let mut found = Vec::new();
        self.each(work, &mut |row| {
            if at > 0 || found.last() != Some(&row[0]) {
                held.room(&mut found, 1)?;
                found.push(row[at]);
            }
            Ok(())
        })?;
        if at > 0 {
            work.steps(found.len() * (usize::BITS - found.len().leading_zeros()) as usize)?;
            found.sort_unstable();
            found.dedup();
        }
        Ok((found, held))
    }
}

/// Sorts flat rows of `width` and drops repeats; `held` holds `data`'s capacity.
pub fn sort_rows(
    width: usize,
    data: &mut Vec<u32>,
    held: &mut Ticket,
    work: &mut Work,
) -> Done<()> {
    if width == 0 {
        data.clear();
        return Ok(());
    }
    let count = data.len() / width;
    if count < 2 {
        return Ok(());
    }
    work.steps(count * (usize::BITS - count.leading_zeros()) as usize)?;
    let replaced = data.capacity() * size_of::<u32>();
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
    held.release(count * size_of::<u32>() + replaced);
    Ok(())
}

/// Prefixes sorted, the tails of equal prefixes united, and empty ones dropped; `held` holds
/// the capacity of `data` and `tails`.
pub fn sort_tails(
    width: usize,
    data: Vec<u32>,
    tails: Vec<HybridSet>,
    held: &mut Ticket,
    work: &mut Work,
) -> Done<(Vec<u32>, Vec<HybridSet>)> {
    let prefix = width - 1;
    let count = tails.len();
    work.steps(count * (usize::BITS - count.leading_zeros()) as usize + 1)?;
    let replaced = data.capacity() * size_of::<u32>() + tails.capacity() * size_of::<HybridSet>();
    let ordering = count * size_of::<usize>();
    held.add(ordering + data.len() * size_of::<u32>() + count * size_of::<HybridSet>())?;
    let mut order: Vec<usize> = (0..count).collect();
    let key = |at: usize| &data[at * prefix..(at + 1) * prefix];
    order.sort_by(|&x, &y| key(x).cmp(key(y)));
    let mut kept: Vec<u32> = Vec::with_capacity(data.len());
    let mut united: Vec<HybridSet> = Vec::with_capacity(count);
    for &at in &order {
        let same = !united.is_empty() && (prefix == 0 || &kept[kept.len() - prefix..] == key(at));
        if same {
            let last = united.last_mut().expect("a tail");
            *last = last.union(&tails[at], work)?;
        } else {
            kept.extend_from_slice(key(at));
            united.push(tails[at].clone());
        }
    }
    drop(order);
    drop(tails);
    drop(data);
    let mut write = 0;
    for read in 0..united.len() {
        if !united[read].is_empty() {
            kept.copy_within(read * prefix..(read + 1) * prefix, write * prefix);
            united.swap(read, write);
            write += 1;
        }
    }
    kept.truncate(write * prefix);
    united.truncate(write);
    held.release(ordering + replaced);
    Ok((kept, united))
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
    match (&left.tails, &right.tails) {
        (Some(x), Some(y)) => return tails_operation(operation, left, x, right, y, below, work),
        (Some(x), None) => {
            let right = right.grouped(below, work)?;
            let y = right.tails.as_deref().expect("grouped rows have tails");
            return tails_operation(operation, left, x, &right, y, below, work);
        }
        (None, Some(y)) => {
            let left = left.grouped(below, work)?;
            let x = left.tails.as_deref().expect("grouped rows have tails");
            return tails_operation(operation, &left, x, right, y, below, work);
        }
        (None, None) => {}
    }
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
            _held: held,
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
            (Some(a), Some(b)) => match a.cmp(b) {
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
        _held: held,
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
    fn key(rows: &Rows, at: usize) -> &[u32] {
        let prefix = rows.width - 1;
        &rows.data[at * prefix..(at + 1) * prefix]
    }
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
            _ => key(left, i).cmp(key(right, j)),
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
            data.extend_from_slice(row);
            held.room(&mut tails, 1)?;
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
        _held: held,
    })
}
