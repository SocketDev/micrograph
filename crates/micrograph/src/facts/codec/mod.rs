mod columns;
mod layout;
mod numbers;
mod positions;
mod read;
#[cfg(test)]
mod tests;
mod write;

use crate::facts::model::Document;
use crate::work::{Done, Work, error};

pub(crate) use layout::identity;
pub(crate) use layout::{DeclarationKeys, numbered};
pub(crate) use read::{declare, mark_exact_value};
pub(crate) use write::Declarations;

pub fn read(bytes: &[u8], work: &mut Work) -> Done<Document> {
    read::read(bytes, work)
}

pub fn write(document: &Document, out: &mut impl std::io::Write, work: &mut Work) -> Done<()> {
    let text = write::text(document)?;
    out.write_all(text.as_bytes())
        .or_else(|problem| error(problem.to_string()))
}
