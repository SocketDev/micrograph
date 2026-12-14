use crate::facts::model::Document;
use crate::work::{Done, Work};

pub fn read(bytes: &[u8], work: &mut Work) -> Done<Document> {
    todo!()
}

pub fn write(document: &Document, out: &mut impl std::io::Write, work: &mut Work) -> Done<()> {
    todo!()
}
