use crate::work::{Done, Ticket, error};

/// Encoding choices as switches; `CHOSEN` is the form written.
#[derive(Clone, Copy, Debug)]
pub struct Encoding {
    pub numerals: bool,
    pub gaps: bool,
    pub deltas: bool,
    pub runs: bool,
    pub pool: bool,
}

pub const CHOSEN: Encoding = Encoding {
    numerals: true,
    gaps: true,
    deltas: true,
    runs: true,
    pool: true,
};

/// Every natural a column holds fits: `natural` values are integers below 1e21.
pub type Nat = u128;

const FINAL: &[u8; 32] = b"0123456789abcdefghijklmnopqrstuv";
const MORE: &[u8; 56] = b"wxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_-!#$%'()*+,/:;=?@[]^`{|}~";
const REPEAT: u8 = b'.';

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

pub fn write_numbers(values: &[Nat], encoding: Encoding, out: &mut String) {
    let mut at = 0;
    let mut first = true;
    while at < values.len() {
        let value = values[at];
        let mut end = at + 1;
        while end < values.len() && values[end] == value {
            end += 1;
        }
        let run = end - at;
        if encoding.numerals {
            let one = numeral_len(value);
            let repeated = one + 1 + numeral_len(run as Nat - 1);
            if encoding.runs && run > 1 && repeated < run * one {
                numeral(value, out);
                out.push(REPEAT as char);
                numeral(run as Nat - 1, out);
            } else {
                for _ in 0..run {
                    numeral(value, out);
                }
            }
        } else {
            let text = value.to_string();
            let repeated = text.len() + 2 + (run - 1).to_string().len();
            let spelled = run * (text.len() + 1) - 1;
            let mut push = |text: &str| {
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str(text);
            };
            if encoding.runs && run > 1 && repeated < spelled {
                push(&text);
                push(&format!("-{}", run - 1));
            } else {
                for _ in 0..run {
                    push(&text);
                }
            }
        }
        at = end;
    }
}

pub fn numbers_json(values: &[Nat], encoding: Encoding, out: &mut String) {
    out.push(if encoding.numerals { '"' } else { '[' });
    write_numbers(values, encoding, out);
    out.push(if encoding.numerals { '"' } else { ']' });
}

pub fn read_numbers(
    value: &serde_json::Value,
    encoding: Encoding,
    ticket: &mut Ticket,
) -> Done<Vec<Nat>> {
    let mut out: Vec<Nat> = Vec::new();
    match value {
        serde_json::Value::String(text) if encoding.numerals => {
            let (base, more) = (FINAL.len() as Nat, MORE.len() as Nat);
            let (mut rest, mut count, mut offset, mut repeat) = (0 as Nat, 0u32, 0 as Nat, false);
            for byte in text.bytes() {
                if byte == REPEAT && !repeat && count == 0 && !out.is_empty() {
                    repeat = true;
                    continue;
                }
                let Some((last, digit)) = digit_of(byte) else {
                    return error(format!("{:?} is no numeral digit", byte as char));
                };
                if last {
                    let Some(number) = rest
                        .checked_mul(base)
                        .and_then(|rest| rest.checked_add(digit as Nat))
                        .and_then(|rest| rest.checked_add(offset))
                    else {
                        return too_large();
                    };
                    if repeat {
                        run(&mut out, number, ticket)?;
                        repeat = false;
                    } else {
                        out.push(number);
                    }
                    (rest, count, offset) = (0, 0, 0);
                } else {
                    let Some(next) = more
                        .checked_pow(count)
                        .and_then(|power| base.checked_mul(power))
                        .and_then(|step| offset.checked_add(step))
                        .zip(
                            rest.checked_mul(more)
                                .and_then(|rest| rest.checked_add(digit as Nat)),
                        )
                    else {
                        return too_large();
                    };
                    (offset, rest) = next;
                    count += 1;
                }
            }
            if count > 0 || repeat {
                return error("Numbers end inside a numeral");
            }
        }
        serde_json::Value::Array(items) if !encoding.numerals => {
            for item in items {
                match (item.as_u64(), item.as_i64(), item.as_f64()) {
                    (Some(number), _, _) => out.push(number as Nat),
                    (None, Some(negative), _) if negative < 0 && !out.is_empty() => {
                        run(&mut out, negative.unsigned_abs() as Nat, ticket)?;
                    }
                    (None, None, Some(large))
                        if large.fract() == 0.0 && (0.0..1e21).contains(&large) =>
                    {
                        out.push(large as Nat)
                    }
                    _ => return error("Numbers hold a value that is no number"),
                }
            }
        }
        _ => return error("Numbers are not in their form"),
    }
    Ok(out)
}

fn too_large() -> Done<Vec<Nat>> {
    error("A numeral is too large")
}

fn run(out: &mut Vec<Nat>, more: Nat, ticket: &mut Ticket) -> Done<()> {
    let Some(&previous) = out.last() else {
        return error("A run follows no number");
    };
    let Ok(more) = usize::try_from(more) else {
        return error("A run is too long");
    };
    let Some(bytes) = more.checked_mul(size_of::<Nat>()) else {
        return error("A run is too long");
    };
    ticket.add(bytes)?;
    out.extend(std::iter::repeat_n(previous, more));
    Ok(())
}

pub fn is_numbers(value: &serde_json::Value, encoding: Encoding) -> bool {
    match value {
        serde_json::Value::String(_) => encoding.numerals,
        serde_json::Value::Array(items) => {
            !encoding.numerals && items.iter().all(|item| item.is_number())
        }
        _ => false,
    }
}

pub fn tuples_to_numbers(rows: &[Vec<Nat>], width: usize, encoding: Encoding) -> Vec<Nat> {
    let mut out = Vec::with_capacity(rows.len() * width);
    for column in 0..width {
        for (at, row) in rows.iter().enumerate() {
            let previous = at.checked_sub(1).map(|before| &rows[before]);
            let value = row[column];
            out.push(match previous {
                Some(previous) if column == 0 && encoding.gaps => value - previous[0],
                Some(previous)
                    if column > 0 && encoding.deltas && previous[..column] == row[..column] =>
                {
                    value - previous[column]
                }
                _ => value,
            });
        }
    }
    out
}

pub fn numbers_to_tuples(numbers: &[Nat], width: usize, encoding: Encoding) -> Done<Vec<Vec<Nat>>> {
    if width == 0 {
        return Ok(if numbers.is_empty() {
            vec![Vec::new()]
        } else {
            return error("Numbers of no column");
        });
    }
    if !numbers.len().is_multiple_of(width) {
        return error("Numbers hold no whole tuples");
    }
    let count = numbers.len() / width;
    let mut rows: Vec<Vec<Nat>> = vec![Vec::with_capacity(width); count];
    for at in 0..count {
        for column in 0..width {
            let written = numbers[column * count + at];
            let value = match at.checked_sub(1) {
                Some(before) if column == 0 && encoding.gaps => {
                    rows[before][0].checked_add(written)
                }
                Some(before)
                    if column > 0
                        && encoding.deltas
                        && rows[before][..column] == rows[at][..column] =>
                {
                    rows[before][column].checked_add(written)
                }
                _ => Some(written),
            };
            let Some(value) = value else {
                return error("A number is out of range");
            };
            rows[at].push(value);
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Random;

    const ALL: [Encoding; 3] = [
        CHOSEN,
        Encoding {
            numerals: false,
            gaps: false,
            deltas: false,
            runs: false,
            pool: false,
        },
        Encoding {
            numerals: false,
            gaps: true,
            deltas: true,
            runs: true,
            pool: false,
        },
    ];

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
                CHOSEN,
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
    fn numbers_round_trip_in_every_encoding() {
        let mut random = Random(9);
        for encoding in ALL {
            for _ in 0..200 {
                let width = 1 + random.index(3);
                let mut rows: Vec<Vec<Nat>> = (0..random.index(20))
                    .map(|_| (0..width).map(|_| random.below(5) as Nat).collect())
                    .collect();
                rows.sort();
                rows.dedup();
                let numbers = tuples_to_numbers(&rows, width, encoding);
                let mut text = String::new();
                numbers_json(&numbers, encoding, &mut text);
                let json: serde_json::Value = serde_json::from_str(&text).unwrap();
                assert!(is_numbers(&json, encoding));
                let read =
                    read_numbers(&json, encoding, &mut crate::work::unmetered().ticket()).unwrap();
                assert_eq!(read, numbers);
                if !rows.is_empty() {
                    assert_eq!(numbers_to_tuples(&read, width, encoding).unwrap(), rows);
                }
            }
        }
    }

    #[test]
    fn runs_are_written_only_where_shorter() {
        let mut text = String::new();
        write_numbers(&[3, 3], CHOSEN, &mut text);
        assert_eq!(text, "33");
        text.clear();
        write_numbers(&[3, 3, 3, 3], CHOSEN, &mut text);
        assert_eq!(text, "3.3");
    }
}
