//! Type erasure and identity shared by byte and unit-coordinate fields.

use std::{
    any::Any,
    marker::PhantomData,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use crate::ConfigurationError;

pub(crate) type Key = usize;
pub(crate) type Value = Arc<dyn Any + Send + Sync>;
pub(crate) type Compare<T> = dyn Fn(&T, &T) -> bool + Send + Sync;

pub(crate) fn next_key() -> Key {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |key| {
        key.checked_add(1)
    })
    .expect("extension keys exhausted")
}

/// A typed field identity for reading a value without owning its definition.
pub struct StateFieldReader<T> {
    pub(crate) key: Key,
    marker: PhantomData<fn() -> T>,
}

impl<T> StateFieldReader<T> {
    pub(crate) fn new() -> Self {
        Self {
            key: next_key(),
            marker: PhantomData,
        }
    }
}

impl<T> Copy for StateFieldReader<T> {}

impl<T> Clone for StateFieldReader<T> {
    fn clone(&self) -> Self {
        *self
    }
}

pub(crate) fn from_value<T: Send + Sync + 'static>(
    value: Value,
) -> Result<Arc<T>, ConfigurationError> {
    value
        .downcast()
        .map_err(|_| ConfigurationError::InvalidValueType)
}

// These native scalars represent JS primitives, not boxed objects. In
// particular NaN differs from itself even if its allocation did not change.
fn scalar_equal(a: &dyn Any, b: &dyn Any) -> Option<bool> {
    macro_rules! scalar {($($t:ty),*)=>{$(if let Some(a)=a.downcast_ref::<$t>() {return Some(b.downcast_ref::<$t>()==Some(a));})*}}
    scalar!(
        f64,
        bool,
        String,
        &'static str,
        usize,
        isize,
        u8,
        u16,
        u32,
        u64,
        i8,
        i16,
        i32,
        i64,
        f32
    );
    None
}

// Owned fields wrap each update result in a fresh Arc. Only primitive values
// can compare equal by default.
pub(crate) fn default_owned_compare<T: 'static>(compare: &mut Option<Box<Compare<T>>>) {
    compare.get_or_insert_with(|| Box::new(|a, b| scalar_equal(a, b).unwrap_or(false)));
}

pub(crate) fn same_value(a: &Value, b: &Value) -> bool {
    scalar_equal(a.as_ref(), b.as_ref()).unwrap_or_else(|| Arc::ptr_eq(a, b))
}

pub(crate) fn update_value<T: Send + Sync + 'static>(
    previous: Value,
    update: impl FnOnce(&Arc<T>) -> Result<Arc<T>, ConfigurationError>,
    compare: Option<&Compare<T>>,
) -> Result<(Value, bool), ConfigurationError> {
    let previous = from_value(previous)?;
    let next = update(&previous)?;
    let equal = compare.map_or_else(
        || Arc::ptr_eq(&previous, &next),
        |equal| equal(&previous, &next),
    );
    if equal {
        Ok((previous, false))
    } else {
        Ok((next, true))
    }
}
