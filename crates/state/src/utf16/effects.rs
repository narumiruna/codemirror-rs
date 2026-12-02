//! Typed transaction effects with lossless coordinate mapping.

use std::{fmt, sync::Arc};

use crate::{Annotation, AnnotationType};

use super::ChangeDesc;

type Mapper = dyn Fn(&Annotation, &ChangeDesc) -> Option<Annotation> + Send + Sync;

/// A key with an optional mapper that reads UTF-16 unit coordinates.
pub struct StateEffectType<T> {
    key: AnnotationType<T>,
    mapper: Option<Arc<Mapper>>,
}

impl<T: Send + Sync + 'static> StateEffectType<T> {
    /// Define an effect that survives position mapping unchanged.
    pub fn new() -> Self {
        Self {
            key: AnnotationType::new(),
            mapper: None,
        }
    }

    /// Define a positional effect. Return `None` to drop the effect.
    pub fn with_mapping(
        map: impl Fn(&T, &ChangeDesc) -> Option<T> + Send + Sync + 'static,
    ) -> Self {
        let key = AnnotationType::new();
        let mapper = {
            let key = key.clone();
            Arc::new(move |value: &Annotation, changes: &ChangeDesc| {
                map(value.get(&key)?, changes).map(|value| key.of(value))
            })
        };
        Self {
            key,
            mapper: Some(mapper),
        }
    }

    pub fn of(&self, value: T) -> StateEffect {
        StateEffect {
            value: self.key.of(value),
            mapper: self.mapper.clone(),
        }
    }
}

impl<T: Send + Sync + 'static> Default for StateEffectType<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Clone for StateEffectType<T> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            mapper: self.mapper.clone(),
        }
    }
}

/// A typed value that can map through a lossless change description.
#[derive(Clone)]
pub struct StateEffect {
    value: Annotation,
    mapper: Option<Arc<Mapper>>,
}

impl StateEffect {
    pub fn get<T: Send + Sync + 'static>(&self, kind: &StateEffectType<T>) -> Option<&T> {
        self.value.get(&kind.key)
    }

    /// Run the mapper even for an empty change description.
    pub fn map(&self, changes: &ChangeDesc) -> Option<Self> {
        let Some(mapper) = &self.mapper else {
            return Some(self.clone());
        };
        Some(Self {
            value: mapper(&self.value, changes)?,
            mapper: self.mapper.clone(),
        })
    }

    pub fn map_all(effects: &[Self], changes: &ChangeDesc) -> Vec<Self> {
        effects
            .iter()
            .filter_map(|effect| effect.map(changes))
            .collect()
    }

    /// Check whether both effects share one type and value allocation.
    pub fn same_value(&self, other: &Self) -> bool {
        self.value.same_value(&other.value)
    }
}

impl fmt::Debug for StateEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StateEffect").finish_non_exhaustive()
    }
}
