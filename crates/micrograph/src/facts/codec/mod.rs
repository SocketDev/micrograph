mod columns;
mod depth;
mod layout;
mod numbers;
mod positions;
mod read;
#[cfg(test)]
mod tests;
mod write;

use crate::facts::model::Document;
use crate::work::{Done, Work, error};

pub(crate) use depth::fits;
pub(crate) use layout::{column_json, identity};

pub fn read(bytes: &[u8], work: &mut Work) -> Done<Document> {
    read::read(bytes, work)
}

pub fn write(document: &Document, out: &mut impl std::io::Write, work: &mut Work) -> Done<()> {
    let text = write::text(document, work)?;
    let _text = work.take(text.capacity())?;
    out.write_all(text.as_bytes())
        .or_else(|problem| error(problem.to_string()))
}
