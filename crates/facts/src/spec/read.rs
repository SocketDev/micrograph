use super::error::{Compiled, fail};
use super::json::{Json, Members, entries};

pub fn object<'a>(value: Option<&'a Json>, at: &str) -> Compiled<&'a Members> {
    match value {
        Some(Json::Object(members)) => Ok(members),
        _ => fail(at, "is no object"),
    }
}

pub fn list<'a>(value: Option<&'a Json>, at: &str) -> Compiled<&'a [Json]> {
    match value {
        Some(Json::Array(elements)) => Ok(elements),
        _ => fail(at, "is no list"),
    }
}

pub fn text<'a>(value: Option<&'a Json>, at: &str) -> Compiled<&'a str> {
    match value {
        Some(Json::String(text)) => Ok(text),
        _ => fail(at, "is no string"),
    }
}

pub fn texts(value: Option<&Json>, at: &str) -> Compiled<Vec<String>> {
    list(value, at)?
        .iter()
        .enumerate()
        .map(|(index, entry)| text(Some(entry), &format!("{at}[{index}]")).map(str::to_string))
        .collect()
}

pub fn flag(value: Option<&Json>, at: &str, absent: bool) -> Compiled<bool> {
    match value {
        None => Ok(absent),
        Some(Json::Bool(flag)) => Ok(*flag),
        Some(_) => fail(at, "is no boolean"),
    }
}

pub fn named(names: &[String], name: &str, what: &str, at: &str) -> Compiled<usize> {
    match names.iter().position(|each| each == name) {
        Some(found) => Ok(found),
        None => fail(at, format!("names no {what} {name}")),
    }
}

pub fn members<'a>(value: Option<&'a Json>, at: &str) -> Compiled<Vec<(&'a str, &'a Json)>> {
    Ok(entries(object(value, at)?))
}

pub fn paths(value: Option<&Json>, at: &str) -> Compiled<Vec<Vec<String>>> {
    list(value, at)?
        .iter()
        .enumerate()
        .map(|(index, path)| texts(Some(path), &format!("{at}[{index}]")))
        .collect()
}
