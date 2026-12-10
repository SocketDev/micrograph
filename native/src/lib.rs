mod fx;
mod graph;
mod hits;
mod js;
mod model;
mod records;
mod spec;
mod subject_index;
mod subjects;
mod work;

use napi_derive::napi;

#[napi]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
