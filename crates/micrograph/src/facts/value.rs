use crate::facts::model::ValueId;
use crate::overlay::json::Pool;

/// The document's values, one item per distinct value.
pub struct Values {
    pool: Pool,
    ids: Vec<u32>,
}

/// A value as JSON; its column's type says what it is.
pub enum Value<'d> {
    Null,
    Bool(bool),
    Number(f64),
    Text(&'d str),
    List(ValueList<'d>),
    Object(ValueObject<'d>),
}

#[derive(Clone, Copy)]
pub struct ValueList<'d> {
    values: &'d Values,
    at: u32,
}

#[derive(Clone, Copy)]
pub struct ValueObject<'d> {
    values: &'d Values,
    at: u32,
}

impl Values {
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn get(&self, value: ValueId) -> Value<'_> {
        todo!()
    }
}

impl<'d> ValueList<'d> {
    pub fn len(&self) -> usize {
        todo!()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = Value<'d>> + 'd {
        todo!();
        #[allow(unreachable_code)]
        std::iter::empty()
    }
}

impl<'d> ValueObject<'d> {
    /// Members in code-unit order.
    pub fn iter(&self) -> impl Iterator<Item = (&'d str, Value<'d>)> + 'd {
        todo!();
        #[allow(unreachable_code)]
        std::iter::empty()
    }

    pub fn get(&self, name: &str) -> Option<Value<'d>> {
        todo!()
    }
}
