//! A service view of the published objects. Placements carry offsets; only
//! the underlying Tree or TreeBuffer owns cached values.
use std::{
    any::{Any, TypeId},
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

use super::{Body, Object};
use crate::tree::SyntaxNode;

type Values = HashMap<(TypeId, usize), Arc<dyn Any + Send + Sync>>;

/// Values must not own the tree. Use a distinct value type for each service.
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct NodeValues(OnceLock<Box<Mutex<Values>>>);

impl NodeValues {
    fn cached<T: Any + Send + Sync>(&self, row: usize, build: impl FnOnce() -> T) -> Arc<T> {
        let values = self.0.get_or_init(Default::default);
        let key = (TypeId::of::<T>(), row);
        let get = |value: &Arc<dyn Any + Send + Sync>| value.clone().downcast::<T>().unwrap();
        if let Some(hit) = values.lock().unwrap().get(&key) {
            return get(hit);
        }
        // A builder can query another scope. Never call it under the lock.
        let fresh = Arc::new(build());
        get(values.lock().unwrap().entry(key).or_insert(fresh))
    }
}

#[derive(Debug)]
pub(super) struct Stored {
    pub(super) data: Object,
    pub(super) values: NodeValues,
}

impl SyntaxNode<'_> {
    /// Use the physical Tree or a distinct slot for each row of a TreeBuffer.
    /// Without a physical receipt, use the caller's publication-local storage.
    #[doc(hidden)]
    pub fn cached<T: Any + Send + Sync>(
        self,
        fallback: &NodeValues,
        build: impl FnOnce() -> T,
    ) -> Arc<T> {
        let Some(cache) = &self.tree.wast else {
            return fallback.cached(self.id, build);
        };
        let mut i = 0;
        loop {
            let entry = &cache.entries[i];
            let row = match &entry.object().body {
                Body::Tree { children, .. } => {
                    let n =
                        children.partition_point(|&d| cache.entries[i + d].records.end <= self.id);
                    if let Some(&offset) = children.get(n) {
                        i += offset;
                        continue;
                    }
                    debug_assert_eq!(entry.records.end, self.id + 1);
                    0
                }
                // Relative postorder is a bijection with the packed rows.
                Body::Buffer(_) => self.id - entry.records.start,
            };
            return entry.object.values.cached(row, build);
        }
    }
}
