//! Typed transaction effects with lossless coordinate mapping.

use std::{fmt, sync::Arc};

use crate::{Annotation, AnnotationType};

use super::{ChangeDesc, ChangeSet};

type MapCallback<T> = dyn Fn(&T, EffectMapping<'_>) -> EffectMap<T> + Send + Sync;

type NumberMap<T> = dyn Fn(&T, super::numeric::EffectMapping<'_>) -> EffectMap<T> + Send + Sync;
struct Mapping<T> {
    key: AnnotationType<T>,
    map: Box<MapCallback<T>>,
    number: Option<Arc<NumberMap<T>>>,
}

trait Mapper: Send + Sync {
    fn apply_number(
        &self,
        value: &Annotation,
        changes: super::numeric::EffectMapping<'_>,
    ) -> Result<Option<Annotation>, super::numeric::Error>;
    fn apply(&self, value: &Annotation, changes: EffectMapping<'_>) -> Option<Annotation>;
}

impl<T: Send + Sync + 'static> Mapper for Mapping<T> {
    fn apply_number(
        &self,
        value: &Annotation,
        changes: super::numeric::EffectMapping<'_>,
    ) -> Result<Option<Annotation>, super::numeric::Error> {
        Ok(match &self.number {
            Some(f) => match f(value.get(&self.key).expect("effect type"), changes) {
                EffectMap::Keep => Some(value.clone()),
                EffectMap::Replace(v) => Some(self.key.of(v)),
                EffectMap::Drop => None,
            },
            None => match changes {
                super::numeric::EffectMapping::Full(c) => {
                    self.apply(value, EffectMapping::Full(&c.to_checked()?))
                }
                super::numeric::EffectMapping::Description(c) => {
                    self.apply(value, EffectMapping::Description(&c.to_checked()?))
                }
            },
        })
    }
    fn apply(&self, value: &Annotation, changes: EffectMapping<'_>) -> Option<Annotation> {
        match (self.map)(value.get(&self.key)?, changes) {
            EffectMap::Keep => Some(value.clone()),
            EffectMap::Replace(new) => Some(self.key.of(new)),
            EffectMap::Drop => None,
        }
    }
}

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

pub use crate::EffectMap;

/// A key with an optional mapper that reads UTF-16 unit coordinates.
pub struct StateEffectType<T> {
    key: AnnotationType<T>,
    mapper: Option<Arc<Mapping<T>>>,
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
        let mapper = Arc::new(Mapping {
            key: key.clone(),
            map: Box::new(map),
            number: None,
        });
        Self {
            key,
            mapper: Some(mapper),
        }
    }

    /// Define a mapper that accepts exact Number geometry on either editor.
    pub fn with_numeric_mapping(
        map: impl Fn(&T, super::numeric::EffectMapping<'_>) -> EffectMap<T> + Send + Sync + 'static,
    ) -> Self {
        let map: Arc<NumberMap<T>> = Arc::new(map);
        let checked = map.clone();
        let key = AnnotationType::new();
        let mapper = Arc::new(Mapping {
            key: key.clone(),
            number: Some(map),
            map: Box::new(move |v, c| match c {
                EffectMapping::Full(c) => {
                    checked(v, super::numeric::EffectMapping::Full(&c.into()))
                }
                EffectMapping::Description(c) => {
                    checked(v, super::numeric::EffectMapping::Description(&c.into()))
                }
            }),
        });
        Self {
            key,
            mapper: Some(mapper),
        }
    }
    /// Run the type's mapping rule without constructing an effect.
    pub fn map_value(&self, value: &T, changes: EffectMapping<'_>) -> EffectMap<T> {
        self.mapper
            .as_ref()
            .map_or(EffectMap::Keep, |m| (m.map)(value, changes))
    }

    pub fn of(&self, value: T) -> StateEffect {
        StateEffect {
            value: self.key.of(value),
            mapper: self.mapper.clone().map(|m| m as Arc<dyn Mapper>),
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
    mapper: Option<Arc<dyn Mapper>>,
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
            value: mapper.apply(&self.value, mapping)?,
            mapper: self.mapper.clone(),
        })
    }

    pub fn map_all(effects: &[Self], changes: &ChangeDesc) -> Vec<Self> {
        EffectMapping::Description(changes).map_effects(effects)
    }

    pub fn map_number(
        &self,
        mapping: super::numeric::EffectMapping<'_>,
    ) -> Result<Option<Self>, super::numeric::Error> {
        let Some(mapper) = &self.mapper else {
            return Ok(Some(self.clone()));
        };
        Ok(mapper
            .apply_number(&self.value, mapping)?
            .map(|value| Self {
                value,
                mapper: self.mapper.clone(),
            }))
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
