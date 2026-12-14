use std::ops::Deref;

use napi::bindgen_prelude::{
    BufferSlice, FromNapiValue, Int32ArraySlice, TypeName, Uint32ArraySlice, ValidateNapiValue,
};
use napi::{ValueType, sys};

/// A host buffer's or typed array's items, copied while the call holds the
/// JS thread: once it returns, the host may change or detach the buffer,
/// freeing its memory.
pub struct Copied<T>(Vec<T>);

pub trait Viewed: Copy {
    type View<'env>: FromNapiValue + TypeName + ValidateNapiValue + Deref<Target = [Self]>;
}

impl Viewed for u8 {
    type View<'env> = BufferSlice<'env>;
}

impl Viewed for i32 {
    type View<'env> = Int32ArraySlice<'env>;
}

impl Viewed for u32 {
    type View<'env> = Uint32ArraySlice<'env>;
}

impl<T> Copied<T> {
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T> Deref for Copied<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T: Viewed> FromNapiValue for Copied<T> {
    unsafe fn from_napi_value(env: sys::napi_env, value: sys::napi_value) -> napi::Result<Self> {
        let view = unsafe { T::View::from_napi_value(env, value) }?;
        Ok(Copied(view.to_vec()))
    }
}

impl<T: Viewed> TypeName for Copied<T> {
    fn type_name() -> &'static str {
        T::View::type_name()
    }

    fn value_type() -> ValueType {
        T::View::value_type()
    }
}

impl<T: Viewed> ValidateNapiValue for Copied<T> {
    unsafe fn validate(
        env: sys::napi_env,
        value: sys::napi_value,
    ) -> napi::Result<sys::napi_value> {
        unsafe { T::View::validate(env, value) }
    }
}
