mod columns;
mod layout;
mod numbers;
mod read;
#[cfg(test)]
mod tests;
mod write;

use crate::facts::model::Document;
use crate::work::{Done, Work, error};

pub(crate) use layout::identity;
pub use numbers::{CHOSEN, Encoding};

pub fn read(bytes: &[u8], work: &mut Work) -> Done<Document> {
    read::read(bytes, CHOSEN, work)
}

pub fn write(document: &Document, out: &mut impl std::io::Write, work: &mut Work) -> Done<()> {
    let text = write::text(document, CHOSEN)?;
    out.write_all(text.as_bytes())
        .or_else(|problem| error(problem.to_string()))
}

pub fn read_with(bytes: &[u8], encoding: Encoding, work: &mut Work) -> Done<Document> {
    read::read(bytes, encoding, work)
}

pub fn text_with(document: &Document, encoding: Encoding) -> Done<String> {
    write::text(document, encoding)
}
