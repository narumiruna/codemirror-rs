//! Typed transaction effects with lossless coordinate mapping.

use std::{fmt, sync::Arc};

use crate::{Annotation, AnnotationType};

use super::{ChangeDesc, ChangeSet};

type Mapper = dyn Fn(&Annotation, EffectMapping<'_>) -> Option<Annotation> + Send + Sync;

/// The edit used to map an effect into its new coordinates.
#[derive(Clone, Copy, Debug)]
pub enum EffectMapping<'a> {
    /// An edit with its exact inserted UTF-16 text.
    Full(&'a ChangeSet),
    /// Only the edit geometry is available to the mapper.
    Description(&'a ChangeDesc),
}

impl<'a> EffectMapping<'a> {
    /// The edit geometry, with or without inserted text.
    pub fn desc(self) -> &'a ChangeDesc {
        match self {
            Self::Full(changes) => changes.desc(),
            Self::Description(desc) => desc,
        }
    }

    /// Map effects in input order, even for an identity edit. Omit dropped effects.
    pub fn map_effects(self, effects: &[StateEffect]) -> Vec<StateEffect> {
        effects
            .iter()
            .filter_map(|effect| effect.map_with(self))
            .collect()
    }
}

/// The result of mapping a typed effect into new coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EffectMap<T> {
    /// Keep the original value and its allocation identity.
    Keep,
    /// Use a new value with a distinct allocation.
    Replace(T),
    /// Remove the effect.
    Drop,
}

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

    /// Define a positional effect. Return a new value or `None` to drop it.
    pub fn with_mapping(
        map: impl Fn(&T, &ChangeDesc) -> Option<T> + Send + Sync + 'static,
    ) -> Self {
        Self::with_mapping_result(move |value, changes| {
            map(value, changes).map_or(EffectMap::Drop, EffectMap::Replace)
        })
    }

    /// Define a positional effect that can keep its value's allocation.
    pub fn with_mapping_result(
        map: impl Fn(&T, &ChangeDesc) -> EffectMap<T> + Send + Sync + 'static,
    ) -> Self {
        Self::with_effect_mapping_result(move |value, mapping| map(value, mapping.desc()))
    }

    /// Define an effect that can inspect inserted text when a full edit is
    /// available. Return a new value or `None` to drop it.
    pub fn with_effect_mapping(
        map: impl Fn(&T, EffectMapping<'_>) -> Option<T> + Send + Sync + 'static,
    ) -> Self {
        Self::with_effect_mapping_result(move |value, mapping| {
            map(value, mapping).map_or(EffectMap::Drop, EffectMap::Replace)
        })
    }

    /// Define a full-aware mapper that can keep the original value allocation.
    pub fn with_effect_mapping_result(
        map: impl Fn(&T, EffectMapping<'_>) -> EffectMap<T> + Send + Sync + 'static,
    ) -> Self {
        let key = AnnotationType::new();
        let mapper = {
            let key = key.clone();
            Arc::new(move |value: &Annotation, changes: EffectMapping<'_>| {
                match map(value.get(&key)?, changes) {
                    EffectMap::Keep => Some(value.clone()),
                    EffectMap::Replace(new_value) => Some(key.of(new_value)),
                    EffectMap::Drop => None,
                }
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

/// A typed value that can map through a lossless edit.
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
        self.map_with(EffectMapping::Description(changes))
    }

    /// Map through a full edit or a description. Run the mapper even for an
    /// identity edit.
    pub fn map_with(&self, mapping: EffectMapping<'_>) -> Option<Self> {
        let Some(mapper) = &self.mapper else {
            return Some(self.clone());
        };
        Some(Self {
            value: mapper(&self.value, mapping)?,
            mapper: self.mapper.clone(),
        })
    }

    pub fn map_all(effects: &[Self], changes: &ChangeDesc) -> Vec<Self> {
        EffectMapping::Description(changes).map_effects(effects)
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
