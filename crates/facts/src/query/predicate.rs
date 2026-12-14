use serde::Deserialize;
use serde_json::{Number, Value, json};

use crate::overlay::chunks::pointer_token;
use crate::overlay::json::{Id, PARSED_BYTES, Pool, View};
use crate::overlay::types::{ValueType, property_at};
use crate::query::engine::glob_matches;
use crate::query::node::Arg;
use crate::util::bytes::HeapBytes;
use crate::util::interner::Symbol;
use crate::util::js::{canonical_json, number, read_number};
use crate::util::lists::{has_bit, set_bit};
use crate::work::{Done, Rule, Ticket, Work, error, query_error};

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Order {
    #[serde(rename = "<")]
    Below,
    #[serde(rename = "<=")]
    AtMost,
    #[serde(rename = ">")]
    Above,
    #[serde(rename = ">=")]
    AtLeast,
}

impl Order {
    fn name(self) -> &'static str {
        match self {
            Order::Below => "<",
            Order::AtMost => "<=",
            Order::Above => ">",
            Order::AtLeast => ">=",
        }
    }

    pub(crate) fn holds(self, x: f64, y: f64) -> bool {
        match self {
            Order::Below => x < y,
            Order::AtMost => x <= y,
            Order::Above => x > y,
            Order::AtLeast => x >= y,
        }
    }
}

/// A test of one overlay value (`Pred`), as the wrapper sends it.
#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "pred", rename_all = "lowercase", deny_unknown_fields)]
pub enum Pred {
    Eq {
        #[serde(deserialize_with = "json_value")]
        value: Value,
    },
    In {
        values: Vec<Value>,
    },
    Cmp {
        op: Order,
        #[serde(deserialize_with = "read_number")]
        value: f64,
    },
    Glob {
        #[serde(rename = "match")]
        match_: Arg,
    },
    Field {
        name: String,
        test: Box<Pred>,
    },
    Any {
        test: Box<Pred>,
    },
    And {
        tests: Vec<Pred>,
    },
    Or {
        tests: Vec<Pred>,
    },
    Not {
        test: Box<Pred>,
    },
    // A unit variant would let unknown members through.
    Exists {},
}

// Unlike an `Option`, a member left out is refused, not read as null.
fn json_value<'de, D: serde::Deserializer<'de>>(read: D) -> Result<Value, D::Error> {
    Value::deserialize(read)
}

impl Pred {
    pub fn name(&self) -> &'static str {
        match self {
            Pred::Eq { .. } => "eq",
            Pred::In { .. } => "in",
            Pred::Cmp { .. } => "cmp",
            Pred::Glob { .. } => "glob",
            Pred::Field { .. } => "field",
            Pred::Any { .. } => "any",
            Pred::And { .. } => "and",
            Pred::Or { .. } => "or",
            Pred::Not { .. } => "not",
            Pred::Exists {} => "exists",
        }
    }

    pub fn tests(&self) -> &[Pred] {
        match self {
            Pred::Field { test, .. } | Pred::Any { test } | Pred::Not { test } => {
                std::slice::from_ref(test)
            }
            Pred::And { tests } | Pred::Or { tests } => tests,
            _ => &[],
        }
    }

    /// With each glob's values as `globs` gives them.
    pub fn resolve(&self, globs: &mut dyn FnMut(&Arg) -> Done<Vec<String>>) -> Done<Resolved> {
        let mut each = |tests: &[Pred]| -> Done<Vec<Resolved>> {
            tests.iter().map(|test| test.resolve(globs)).collect()
        };
        Ok(match self {
            Pred::Eq { value } => Resolved::Eq(value.clone()),
            Pred::In { values } => Resolved::In(values.clone()),
            Pred::Cmp { op, value } => Resolved::Cmp(*op, *value),
            Pred::Glob { match_ } => Resolved::Glob(globs(match_)?),
            Pred::Field { name, test } => {
                Resolved::Field(name.clone(), Box::new(test.resolve(globs)?))
            }
            Pred::Any { test } => Resolved::Any(Box::new(test.resolve(globs)?)),
            Pred::And { tests } => Resolved::And(each(tests)?),
            Pred::Or { tests } => Resolved::Or(each(tests)?),
            Pred::Not { test } => Resolved::Not(Box::new(test.resolve(globs)?)),
            Pred::Exists {} => Resolved::Exists,
        })
    }
}

static ANY: ValueType = ValueType::Json;

fn spread<'a>(type_: &'a ValueType, out: &mut Vec<&'a ValueType>) {
    let mut pending = vec![type_];
    while let Some(mut at) = pending.pop() {
        while let ValueType::Named { value, .. } = at {
            at = value;
        }
        match at {
            ValueType::Union(alternatives) => {
                pending.extend(alternatives.iter().rev().map(|(_, type_)| &**type_));
            }
            other => out.push(other),
        }
    }
}

fn admits(types: &[&ValueType], value: &Value) -> Done<bool> {
    let mut pool = Pool::default();
    let id = pool.add(value)?;
    Ok(types.iter().any(|type_| type_.accepts(&pool, id)))
}

fn refused<T>(message: String) -> Done<T> {
    query_error(Rule::Value, message)
}

/// Refuses (C4, C7) a predicate that applies to no value the overlay's
/// declared type gives the place it tests.
pub fn check(pred: &Pred, type_: &ValueType, overlay: &str) -> Done<()> {
    let mut types = Vec::new();
    spread(type_, &mut types);
    typed(pred, &types, overlay)
}

fn typed(pred: &Pred, types: &[&ValueType], spot: &str) -> Done<()> {
    let has = |wanted: fn(&ValueType) -> bool| {
        types
            .iter()
            .any(|type_| matches!(type_, ValueType::Json) || wanted(type_))
    };
    let none = |what: &str| refused(format!("No value at {spot} is {what}"));
    match pred {
        Pred::Eq { value } => {
            if !admits(types, value)? {
                return none(&canonical_json(value));
            }
        }
        Pred::In { values } => {
            if values.is_empty() {
                return refused("in takes one value or more".into());
            }
            if let Some(value) = values
                .iter()
                .map(|value| admits(types, value).map(|admitted| (!admitted).then_some(value)))
                .find_map(Result::transpose)
            {
                return none(&canonical_json(value?));
            }
        }
        Pred::Cmp { value, .. } => {
            if !value.is_finite() {
                return refused(format!("cmp takes a finite number, not {}", number(*value)));
            }
            if !has(|type_| matches!(type_, ValueType::Natural)) {
                return none("a number");
            }
        }
        Pred::Glob { .. } => {
            if !has(|type_| {
                matches!(
                    type_,
                    ValueType::String | ValueType::Hex { .. } | ValueType::Enum(_)
                )
            }) {
                return none("a string");
            }
        }
        Pred::Field { name, test } => {
            let mut below = Vec::new();
            for type_ in types {
                match type_ {
                    ValueType::Json => below.push(&ANY),
                    ValueType::Map { values, .. } => spread(values, &mut below),
                    ValueType::Object { properties, .. } => {
                        if let Some(at) = property_at(properties, name) {
                            spread(&properties[at].1, &mut below);
                        }
                    }
                    _ => {}
                }
            }
            if below.is_empty() {
                return none(&format!("an object with member {name}"));
            }
            typed(test, &below, &format!("{spot}/{}", pointer_token(name)))?;
        }
        Pred::Any { test } => {
            let mut below = Vec::new();
            for type_ in types {
                match type_ {
                    ValueType::Json => below.push(&ANY),
                    ValueType::List { items, .. } => spread(items, &mut below),
                    _ => {}
                }
            }
            if below.is_empty() {
                return none("a list");
            }
            typed(test, &below, &format!("{spot}/"))?;
        }
        Pred::And { tests } | Pred::Or { tests } => {
            if tests.is_empty() {
                return refused(format!("{} takes one test or more", pred.name()));
            }
            for test in tests {
                typed(test, types, spot)?;
            }
        }
        Pred::Not { test } => typed(test, types, spot)?,
        Pred::Exists {} => {}
    }
    Ok(())
}

/// A predicate with its params' values.
#[derive(Debug)]
pub enum Resolved {
    Eq(Value),
    In(Vec<Value>),
    Cmp(Order, f64),
    Glob(Vec<String>),
    Field(String, Box<Resolved>),
    Any(Box<Resolved>),
    And(Vec<Resolved>),
    Or(Vec<Resolved>),
    Not(Box<Resolved>),
    Exists,
}

// Over one pool: equal values are equal ids.
enum Test {
    In(Vec<Id>),
    Cmp(Order, f64),
    Glob(Vec<String>),
    Field(Symbol, Box<Test>),
    Any(Box<Test>),
    And(Vec<Test>),
    Or(Vec<Test>),
    Not(Box<Test>),
    Exists,
}

impl Resolved {
    fn json(&self) -> Value {
        let all = |tests: &[Resolved]| Value::Array(tests.iter().map(Resolved::json).collect());
        match self {
            Resolved::Eq(value) => json!({ "pred": "eq", "value": value }),
            Resolved::In(values) => json!({ "pred": "in", "values": values }),
            Resolved::Cmp(op, value) => json!({
                "pred": "cmp",
                "op": op.name(),
                "value": Number::from_f64(*value).map_or(Value::Null, Value::Number),
            }),
            Resolved::Glob(globs) => json!({ "pred": "glob", "globs": globs }),
            Resolved::Field(name, test) => {
                json!({ "pred": "field", "name": name, "test": test.json() })
            }
            Resolved::Any(test) => json!({ "pred": "any", "test": test.json() }),
            Resolved::And(tests) => json!({ "pred": "and", "tests": all(tests) }),
            Resolved::Or(tests) => json!({ "pred": "or", "tests": all(tests) }),
            Resolved::Not(test) => json!({ "pred": "not", "test": test.json() }),
            Resolved::Exists => json!({ "pred": "exists" }),
        }
    }

    /// Never a canonical JSON text, which cannot start with U+0001.
    pub fn key(&self) -> String {
        format!("\u{1}{}", canonical_json(&self.json()))
    }

    fn test(&self, pool: &mut Pool) -> Done<Test> {
        let mut each = |tests: &[Resolved]| -> Done<Vec<Test>> {
            tests.iter().map(|test| test.test(pool)).collect()
        };
        Ok(match self {
            Resolved::Eq(value) => Test::In(vec![pool.add(value)?]),
            Resolved::In(values) => Test::In(each_value(values, pool)?),
            Resolved::Cmp(op, value) => Test::Cmp(*op, *value),
            Resolved::Glob(globs) => Test::Glob(globs.clone()),
            Resolved::Field(name, test) => {
                Test::Field(pool.symbol(name)?, Box::new(test.test(pool)?))
            }
            Resolved::Any(test) => Test::Any(Box::new(test.test(pool)?)),
            Resolved::And(tests) => Test::And(each(tests)?),
            Resolved::Or(tests) => Test::Or(each(tests)?),
            Resolved::Not(test) => Test::Not(Box::new(test.test(pool)?)),
            Resolved::Exists => Test::Exists,
        })
    }

    /// Of the distinct value texts of `overlay` that `used` names, the
    /// indices of those it holds for, as bits, and the ticket that counts them.
    pub fn holding(
        &self,
        overlay: &str,
        texts: &[String],
        used: &[u64],
        work: &mut Work,
    ) -> Done<(Vec<u64>, Ticket)> {
        let bits = work.take(texts.len().div_ceil(64) * 8)?;
        let mut held = vec![0u64; texts.len().div_ceil(64)];
        let mut pool = Pool::default();
        let mut parsed = work.take(PARSED_BYTES * (self.key().len() + 1))?;
        let test = self.test(&mut pool)?;
        let (mark, base) = (pool.mark(), pool.heap_bytes());
        for (at, text) in texts.iter().enumerate() {
            if !has_bit(used, at) {
                continue;
            }
            work.steps(1 + text.len() / 8)?;
            parsed.resize(parsed.bytes().max(base + PARSED_BYTES * (text.len() + 1)))?;
            let value = match pool.parse(text)? {
                Ok(value) => value,
                Err(problem) => {
                    return error(format!(
                        "Overlay {overlay} holds a value that is no JSON: {problem}"
                    ));
                }
            };
            parsed.resize(parsed.bytes().max(pool.heap_bytes()))?;
            if test.holds(&pool, value, work)? {
                set_bit(&mut held, at);
            }
            pool.truncate(mark);
        }
        Ok((held, bits))
    }
}

fn each_value(values: &[Value], pool: &mut Pool) -> Done<Vec<Id>> {
    values.iter().map(|value| pool.add(value)).collect()
}

impl Test {
    fn holds(&self, pool: &Pool, value: Id, work: &mut Work) -> Done<bool> {
        work.one()?;
        Ok(match self {
            Test::In(wanted) => wanted.contains(&value),
            Test::Cmp(op, bound) => {
                matches!(pool.view(value), View::Number(number) if op.holds(number, *bound))
            }
            Test::Glob(globs) => match pool.view(value) {
                View::Text(text) => {
                    let mut found = false;
                    for glob in globs {
                        work.steps(1 + glob.len() * text.len() / 8)?;
                        if glob_matches(glob, text) {
                            found = true;
                            break;
                        }
                    }
                    found
                }
                _ => false,
            },
            Test::Field(name, test) => match pool.member(value, *name) {
                Some(member) => test.holds(pool, member, work)?,
                None => false,
            },
            Test::Any(test) => match pool.view(value) {
                View::Array(elements) => {
                    let mut found = false;
                    for element in elements {
                        if test.holds(pool, element, work)? {
                            found = true;
                            break;
                        }
                    }
                    found
                }
                _ => false,
            },
            Test::And(tests) => {
                for test in tests {
                    if !test.holds(pool, value, work)? {
                        return Ok(false);
                    }
                }
                true
            }
            Test::Or(tests) => {
                for test in tests {
                    if test.holds(pool, value, work)? {
                        return Ok(true);
                    }
                }
                false
            }
            Test::Not(test) => !test.holds(pool, value, work)?,
            Test::Exists => true,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Order, Pred, Resolved};
    use crate::overlay::json::{PARSED_BYTES, Pool};
    use crate::util::bytes::HeapBytes;
    use crate::util::lists::has_bit;
    use crate::work::unmetered;

    #[test]
    fn tests_each_distinct_value_two_valued() {
        let texts: Vec<String> = [r#"{"a":[1,"x"]}"#, "3", r#""x""#, r#"{"b":1}"#]
            .into_iter()
            .map(String::from)
            .collect();
        let holding = |test: Resolved| {
            let (bits, _) = test
                .holding("o", &texts, &[u64::MAX], &mut unmetered())
                .expect("held");
            (0..texts.len())
                .filter(|&at| has_bit(&bits, at))
                .collect::<Vec<_>>()
        };
        let any_x = Resolved::Field(
            "a".into(),
            Box::new(Resolved::Any(Box::new(Resolved::Eq(json!("x"))))),
        );
        assert_eq!(holding(any_x), vec![0]);
        let above = || Resolved::Cmp(Order::Above, 2.0);
        assert_eq!(holding(above()), vec![1]);
        assert_eq!(holding(Resolved::Not(Box::new(above()))), vec![0, 2, 3]);
        assert_eq!(holding(Resolved::Glob(vec!["?".into()])), vec![2]);
        assert_eq!(holding(Resolved::Glob(Vec::new())), Vec::<usize>::new());
    }

    #[test]
    fn reads_no_member_a_predicate_lacks() {
        for written in [
            r#"{"pred":"exists","test":{"pred":"exists"}}"#,
            r#"{"pred":"eq"}"#,
            r#"{"pred":"not","test":{"pred":"exists"},"tests":[]}"#,
        ] {
            assert!(serde_json::from_str::<Pred>(written).is_err(), "{written}");
        }
        assert!(serde_json::from_str::<Pred>(r#"{"pred":"eq","value":null}"#).is_ok());
    }

    #[test]
    fn parses_within_its_charge() {
        let items = |each: &dyn Fn(usize) -> String| {
            format!("[{}]", (0..4096).map(each).collect::<Vec<_>>().join(","))
        };
        for text in [
            items(&|at| format!("[{at}]")),
            items(&|at| format!("\"{at}\"")),
            items(&|at| format!("{{\"a\":{at}}}")),
            items(&|at| format!("{{\"{at}\":0}}")),
            items(&|at| format!("{{\"{at}\":0,\"a\":0}}")),
            items(&|at| at.to_string()),
            format!("{}{}", "[".repeat(120), "]".repeat(120)),
        ] {
            let mut pool = Pool::default();
            let base = pool.heap_bytes();
            pool.parse(&text).expect("parsed").expect("JSON");
            assert!(3 * (pool.heap_bytes() - base) <= 2 * PARSED_BYTES * (text.len() + 1));
        }
    }

    #[test]
    fn refuses_a_value_that_is_no_json() {
        let texts = vec!["{".to_string()];
        assert!(
            Resolved::Exists
                .holding("o", &texts, &[1], &mut unmetered())
                .is_err()
        );
    }
}
