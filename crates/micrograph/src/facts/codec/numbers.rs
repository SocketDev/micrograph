use crate::work::{Done, Ticket, error};

pub type Nat = u128;

const FINAL: &[u8; 32] = b"0123456789abcdefghijklmnopqrstuv";
const MORE: &[u8; 56] = b"wxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_-!#$%'()*+,/:;=?@[]^`{|}~";
const REPEAT: u8 = b'.';
pub const POSITIONS: char = '&';

const NO_DIGIT: u8 = u8::MAX;

const DIGITS: [u8; 256] = {
    let mut digits = [NO_DIGIT; 256];
    let mut at = 0;
    while at < FINAL.len() {
        digits[FINAL[at] as usize] = at as u8;
        at += 1;
    }
    at = 0;
    while at < MORE.len() {
        digits[MORE[at] as usize] = 64 + at as u8;
        at += 1;
    }
    digits
};

fn digit_of(byte: u8) -> Option<(bool, u8)> {
    match DIGITS[byte as usize] {
        NO_DIGIT => None,
        digit if digit < 64 => Some((true, digit)),
        digit => Some((false, digit - 64)),
    }
}

/// The digits before the last, and the value they and the last digit spell.
fn split(mut value: Nat) -> (u32, Nat) {
    let (base, more) = (FINAL.len() as Nat, MORE.len() as Nat);
    let mut count = 0u32;
    let mut size = base;
    while value >= size {
        value -= size;
        count += 1;
        size = more
            .checked_pow(count)
            .and_then(|power| power.checked_mul(base))
            .unwrap_or(Nat::MAX);
    }
    (count, value)
}

pub fn numeral(value: Nat, out: &mut String) {
    let (base, more) = (FINAL.len() as Nat, MORE.len() as Nat);
    let (count, value) = split(value);
    let (last, mut rest) = (value % base, value / base);
    let mut digits = [0u8; 24];
    for at in (0..count as usize).rev() {
        digits[at] = MORE[(rest % more) as usize];
        rest /= more;
    }
    for &digit in &digits[..count as usize] {
        out.push(digit as char);
    }
    out.push(FINAL[last as usize] as char);
}

fn numeral_len(value: Nat) -> usize {
    split(value).0 as usize + 1
}

pub fn write_numbers(values: &[Nat], out: &mut String) {
    let mut runs = Runs::new(out);
    for &value in values {
        runs.push(value);
    }
    runs.end();
}

/// Numerals written as pushed, a run of one value as a repeat where shorter.
struct Runs<'o> {
    out: &'o mut String,
    value: Nat,
    run: usize,
}

impl<'o> Runs<'o> {
    fn new(out: &'o mut String) -> Runs<'o> {
        Runs {
            out,
            value: 0,
            run: 0,
        }
    }

    pub fn push(&mut self, value: Nat) {
        if self.run > 0 && value == self.value {
            self.run += 1;
            return;
        }
        self.end();
        self.value = value;
        self.run = 1;
    }

    pub fn end(&mut self) {
        let (value, run) = (self.value, self.run);
        self.run = 0;
        let one = numeral_len(value);
        if run > 1 && one + 1 + numeral_len(run as Nat - 1) < run * one {
            numeral(value, self.out);
            self.out.push(REPEAT as char);
            numeral(run as Nat - 1, self.out);
        } else {
            for _ in 0..run {
                numeral(value, self.out);
            }
        }
    }
}

pub fn numbers_json(values: &[Nat], out: &mut String) {
    out.push('"');
    write_numbers(values, out);
    out.push('"');
}

pub fn read_numbers(value: &serde_json::Value, ticket: &mut Ticket) -> Done<Vec<Nat>> {
    match value {
        serde_json::Value::String(text) => parse(text, ticket),
        _ => error("Numbers are not in their form"),
    }
}

/// Numbers, and whether they are marked as positions.
pub fn read_marked(value: &serde_json::Value, ticket: &mut Ticket) -> Done<(bool, Vec<Nat>)> {
    match value {
        serde_json::Value::String(text) => match text.strip_prefix(POSITIONS) {
            Some(rest) => Ok((true, parse(rest, ticket)?)),
            None => Ok((false, parse(text, ticket)?)),
        },
        _ => error("Numbers are not in their form"),
    }
}

/// A numeral's digits so far.
#[derive(Default)]
struct Numeral {
    rest: Nat,
    count: u32,
    offset: Nat,
}

impl Numeral {
    /// The numeral's value once `digit` ends it.
    fn digit(&mut self, last: bool, digit: u8) -> Done<Option<Nat>> {
        let (base, more) = (FINAL.len() as Nat, MORE.len() as Nat);
        if last {
            let Some(number) = self
                .rest
                .checked_mul(base)
                .and_then(|rest| rest.checked_add(digit as Nat))
                .and_then(|rest| rest.checked_add(self.offset))
            else {
                return error("A numeral is too large");
            };
            *self = Numeral::default();
            return Ok(Some(number));
        }
        let Some(next) = more
            .checked_pow(self.count)
            .and_then(|power| base.checked_mul(power))
            .and_then(|step| self.offset.checked_add(step))
            .zip(
                self.rest
                    .checked_mul(more)
                    .and_then(|rest| rest.checked_add(digit as Nat)),
            )
        else {
            return error("A numeral is too large");
        };
        (self.offset, self.rest) = next;
        self.count += 1;
        Ok(None)
    }
}

/// How many numbers `text` holds, their bytes charged to `ticket`; what it
/// cannot read is left to `parse` to refuse.
fn count(text: &str, ticket: &mut Ticket) -> Done<usize> {
    let mut total = 0usize;
    let mut run: Option<Numeral> = None;
    let mut inside = false;
    for byte in text.bytes() {
        if byte == REPEAT {
            if run.is_some() || inside || total == 0 {
                break;
            }
            run = Some(Numeral::default());
            continue;
        }
        let Some((last, digit)) = digit_of(byte) else {
            break;
        };
        let more = match &mut run {
            None => {
                inside = !last;
                Some(usize::from(last))
            }
            Some(numeral) => match numeral.digit(last, digit)? {
                Some(more) => {
                    run = None;
                    usize::try_from(more).ok()
                }
                None => Some(0),
            },
        };
        let Some(sum) = more.and_then(|more| total.checked_add(more)) else {
            return error("A run is too long");
        };
        total = sum;
    }
    match total.checked_mul(size_of::<Nat>()) {
        Some(bytes) => ticket.add(bytes)?,
        None => return error("A run is too long"),
    }
    Ok(total)
}

fn parse(text: &str, ticket: &mut Ticket) -> Done<Vec<Nat>> {
    let mut out: Vec<Nat> = Vec::new();
    if out.try_reserve_exact(count(text, ticket)?).is_err() {
        return error("Numbers are past what memory holds");
    }
    let mut numeral = Numeral::default();
    let mut repeat = false;
    for byte in text.bytes() {
        if byte == REPEAT && !repeat && numeral.count == 0 && !out.is_empty() {
            repeat = true;
            continue;
        }
        let Some((last, digit)) = digit_of(byte) else {
            return error(format!("{:?} is no numeral digit", byte as char));
        };
        if let Some(number) = numeral.digit(last, digit)? {
            if repeat {
                let Some(&previous) = out.last() else {
                    return error("A run follows no number");
                };
                out.extend(std::iter::repeat_n(previous, number as usize));
                repeat = false;
            } else {
                out.push(number);
            }
        }
    }
    if numeral.count > 0 || repeat {
        return error("Numbers end inside a numeral");
    }
    Ok(out)
}

/// `len` sorted tuples, tuple `at`'s column `c` being `number(at, c)`, as a
/// `Numbers` string after `marker`.
pub fn tuples_json(
    marker: Option<char>,
    len: usize,
    width: usize,
    number: impl Fn(usize, usize) -> Nat,
    out: &mut String,
) {
    out.push('"');
    out.extend(marker);
    let shared: Vec<usize> = (1..len)
        .map(|at| {
            (0..width)
                .position(|column| number(at - 1, column) != number(at, column))
                .unwrap_or(width)
        })
        .collect();
    let mut runs = Runs::new(out);
    for column in 0..width {
        for at in 0..len {
            let value = number(at, column);
            runs.push(match at.checked_sub(1) {
                Some(before) if shared[before] >= column => value - number(before, column),
                _ => value,
            });
        }
    }
    runs.end();
    out.push('"');
}

/// Undoes gaps and deltas in place; tuple `at`'s column `c` is then at `c * count + at`.
pub fn numbers_to_tuples(numbers: &mut [Nat], width: usize) -> Done<usize> {
    if width == 0 {
        return if numbers.is_empty() {
            Ok(0)
        } else {
            error("Numbers of no column")
        };
    }
    if !numbers.len().is_multiple_of(width) {
        return error("Numbers hold no whole tuples");
    }
    let count = numbers.len() / width;
    for at in 1..count {
        for column in 0..width {
            let here = column * count + at;
            let Some(value) = numbers[here].checked_add(numbers[here - 1]) else {
                return error("A number is out of range");
            };
            numbers[here] = value;
            if numbers[here] != numbers[here - 1] {
                break;
            }
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Random;

    #[test]
    fn numerals_are_bijective_and_self_delimiting() {
        let mut random = Random(5);
        let mut values: Vec<Nat> = (0..5000).collect();
        values.extend((0..2000).map(|_| (random.below(u64::MAX) as Nat) << random.below(6)));
        values.extend([
            31,
            32,
            32 + 32 * 56 - 1,
            32 + 32 * 56,
            99_999_999_999_999_999_999,
        ]);
        let mut text = String::new();
        for &value in &values {
            numeral(value, &mut text);
        }
        assert_eq!(
            read_numbers(
                &serde_json::Value::String(text),
                &mut crate::work::unmetered().ticket()
            )
            .unwrap(),
            values
        );
        let mut one = String::new();
        numeral(32, &mut one);
        assert_eq!(one, "w0");
    }

    #[test]
    fn numbers_round_trip() {
        let mut random = Random(9);
        for _ in 0..600 {
            let width = 1 + random.index(3);
            let mut rows: Vec<Vec<Nat>> = (0..random.index(20))
                .map(|_| (0..width).map(|_| random.below(5) as Nat).collect())
                .collect();
            rows.sort();
            rows.dedup();
            let mut text = String::new();
            tuples_json(
                None,
                rows.len(),
                width,
                |at, column| rows[at][column],
                &mut text,
            );
            let json: serde_json::Value = serde_json::from_str(&text).unwrap();
            let mut read = read_numbers(&json, &mut crate::work::unmetered().ticket()).unwrap();
            assert_eq!(numbers_to_tuples(&mut read, width).unwrap(), rows.len());
            let columns: Vec<Nat> = (0..width)
                .flat_map(|column| rows.iter().map(move |row| row[column]))
                .collect();
            assert_eq!(read, columns);
        }
    }

    #[test]
    fn runs_are_written_only_where_shorter() {
        let mut text = String::new();
        write_numbers(&[3, 3], &mut text);
        assert_eq!(text, "33");
        text.clear();
        write_numbers(&[3, 3, 3, 3], &mut text);
        assert_eq!(text, "3.3");
    }
}
