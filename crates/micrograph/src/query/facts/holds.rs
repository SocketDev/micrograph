use crate::facts::Value;
use crate::query::engine::glob_matches;
use crate::query::predicate::Resolved;
use crate::work::{Done, Work};

/// Whether a value a fact holds passes a test; a missing value passes none.
pub fn holds(test: &Resolved, value: Option<Value<'_>>, work: &mut Work) -> Done<bool> {
    work.one()?;
    let Some(value) = value else {
        return Ok(false);
    };
    Ok(match test {
        Resolved::Eq(wanted) => equal(&value, wanted),
        Resolved::In(wanted) => wanted.iter().any(|wanted| equal(&value, wanted)),
        Resolved::Cmp(op, bound) => {
            matches!(value, Value::Number(text) if text.parse().is_ok_and(|number| op.holds(number, *bound)))
        }
        Resolved::Glob(globs) => match value {
            Value::Text(text) => {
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
        Resolved::Field(name, test) => match value {
            Value::Object(object) => holds(test, object.get(name), work)?,
            _ => false,
        },
        Resolved::Any(test) => match value {
            Value::List(list) => {
                let mut found = false;
                for item in list.iter() {
                    if holds(test, Some(item), work)? {
                        found = true;
                        break;
                    }
                }
                found
            }
            _ => false,
        },
        Resolved::And(tests) => {
            for test in tests {
                if !holds(test, Some(value), work)? {
                    return Ok(false);
                }
            }
            true
        }
        Resolved::Or(tests) => {
            for test in tests {
                if holds(test, Some(value), work)? {
                    return Ok(true);
                }
            }
            false
        }
        Resolved::Not(test) => !holds(test, Some(value), work)?,
        Resolved::Exists => true,
    })
}

fn equal(value: &Value<'_>, json: &serde_json::Value) -> bool {
    use serde_json::Value as Json;
    match (value, json) {
        (Value::Null, Json::Null) => true,
        (Value::Bool(x), Json::Bool(y)) => x == y,
        (Value::Number(x), Json::Number(y)) => y.as_f64() == x.parse().ok(),
        (Value::Text(x), Json::String(y)) => x == y,
        (Value::List(list), Json::Array(items)) => {
            list.len() == items.len() && list.iter().zip(items).all(|(x, y)| equal(&x, y))
        }
        (Value::Object(object), Json::Object(members)) => {
            object.iter().count() == members.len()
                && members.iter().all(|(name, member)| {
                    object.get(name).is_some_and(|value| equal(&value, member))
                })
        }
        _ => false,
    }
}
