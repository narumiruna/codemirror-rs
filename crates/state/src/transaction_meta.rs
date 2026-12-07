use std::{
    any::Any,
    borrow::Cow,
    fmt,
    marker::PhantomData,
    sync::{Arc, LazyLock},
    time::UNIX_EPOCH,
};

use crate::{ChangeDesc, ConfigurationError, StateContext, Transaction, TransactionValidation};

static USER_EVENT: LazyLock<AnnotationType<String>> = LazyLock::new(AnnotationType::new);
static TIME: LazyLock<AnnotationType<u64>> = LazyLock::new(AnnotationType::new);
static ADD_TO_HISTORY: LazyLock<AnnotationType<bool>> = LazyLock::new(AnnotationType::new);
static REMOTE: LazyLock<AnnotationType<bool>> = LazyLock::new(AnnotationType::new);
static FOCUS_CHANGE: LazyLock<AnnotationType<bool>> = LazyLock::new(AnnotationType::new);
static PRESERVE_REPLACEMENTS: LazyLock<AnnotationType<()>> = LazyLock::new(AnnotationType::new);

pub(crate) fn event_matches(actual: &str, event: &str) -> bool {
    !actual.is_empty()
        && (actual == event
            || actual
                .strip_prefix(event)
                .is_some_and(|rest| rest.starts_with('.')))
}

pub(crate) fn event_matches_units(actual: &[u16], query: &[u16]) -> bool {
    !actual.is_empty()
        && actual
            .strip_prefix(query)
            .is_some_and(|rest| rest.is_empty() || rest.first() == Some(&u16::from(b'.')))
}

pub(crate) fn matches_event_name(annotations: &[Annotation], name: &str) -> bool {
    let Some(first) = annotations
        .iter()
        .find(|a| Arc::ptr_eq(&a.id, &USER_EVENT.id))
    else {
        return false;
    };
    if let Some(label) = first.get(&USER_EVENT) {
        event_matches(label, name)
    } else {
        first.user_event_name_units().is_some_and(|units| {
            event_matches_units(&units, &name.encode_utf16().collect::<Vec<_>>())
        })
    }
}

impl Transaction {
    /// Whether this transaction carries the host focus marker.
    pub fn is_focus_change(&self) -> bool {
        self.annotation(&FOCUS_CHANGE) == Some(&true)
    }

    #[doc(hidden)]
    pub fn mark_focus_change(self) -> Self {
        self.with_annotation(FOCUS_CHANGE.of(true))
    }
    /// The shared annotation key for event names and their dot-separated subtypes.
    pub fn user_event_annotation() -> &'static AnnotationType<String> {
        &USER_EVENT
    }

    /// Add a user event as in a transaction spec. An empty name adds no annotation.
    /// Use [`Self::user_event_annotation`] to attach an explicit empty value.
    pub fn with_user_event(self, event: impl Into<String>) -> Self {
        let event = event.into();
        if event.is_empty() {
            self
        } else {
            self.with_annotation(USER_EVENT.of(event))
        }
    }

    /// Return the first user-event label if it is a valid Rust string, including
    /// an explicit empty value. Do not substitute a later label for a lone surrogate.
    pub fn user_event(&self) -> Option<&str> {
        self.annotation(&USER_EVENT).map(String::as_str)
    }

    /// Match a user event or one of its dot-separated subtypes.
    /// A missing or empty annotation never matches.
    pub fn is_user_event(&self, event: &str) -> bool {
        matches_event_name(&self.annotations, event)
    }

    /// The shared annotation key for a timestamp in milliseconds.
    pub fn time_annotation() -> &'static AnnotationType<u64> {
        &TIME
    }

    /// Record input time for timed undo groups. Consecutive values use the same
    /// clock and represent milliseconds. Without a time, edits do not join by time.
    pub fn with_time(self, milliseconds: u64) -> Self {
        self.with_annotation(TIME.of(milliseconds))
    }

    pub fn time(&self) -> Option<u64> {
        self.annotation(&TIME).copied()
    }

    #[doc(hidden)]
    pub fn with_default_time(self) -> Self {
        if self.time().is_some() {
            return self;
        }
        let millis = UNIX_EPOCH.elapsed().unwrap_or_default().as_millis();
        self.with_time(u64::try_from(millis).unwrap_or(u64::MAX))
    }

    /// Keep accepted replacements even when the original and replacement bytes match.
    /// Fields and history see the accepted edit ranges. Filters still run normally.
    pub fn with_preserved_replacements(self) -> Self {
        self.with_annotation(PRESERVE_REPLACEMENTS.of(()))
    }

    pub(crate) fn preserves_replacements(&self) -> bool {
        self.preserve_spec_replacements || self.annotation(&PRESERVE_REPLACEMENTS).is_some()
    }

    /// The shared annotation key for inclusion in undo history.
    pub fn add_to_history_annotation() -> &'static AnnotationType<bool> {
        &ADD_TO_HISTORY
    }

    /// Set whether the transaction is recorded. When false, apply its changes
    /// and map the existing undo and redo entries without adding an entry.
    pub fn with_add_to_history(self, add: bool) -> Self {
        self.with_annotation(ADD_TO_HISTORY.of(add))
    }

    pub fn add_to_history(&self) -> bool {
        self.annotation(&ADD_TO_HISTORY).copied().unwrap_or(true)
    }

    /// The shared annotation key for edits received from another source.
    pub fn remote_annotation() -> &'static AnnotationType<bool> {
        &REMOTE
    }

    /// Mark the origin. This annotation does not bypass filters or change history.
    pub fn with_remote(self, remote: bool) -> Self {
        self.with_annotation(REMOTE.of(remote))
    }

    pub fn is_remote(&self) -> bool {
        self.annotation(&REMOTE) == Some(&true)
    }

    /// Read all values for this annotation key in transaction order.
    pub fn annotation_values<'a, T: Send + Sync + 'static>(
        &'a self,
        kind: &'a AnnotationType<T>,
    ) -> impl Iterator<Item = &'a T> {
        self.annotations.iter().filter_map(|item| item.get(kind))
    }
}

type Value = Arc<dyn Any + Send + Sync>;
type Validator = Arc<
    dyn Fn(
            &(dyn Any + Send + Sync),
            &Transaction,
            StateContext<'_>,
            TransactionValidation<'_>,
        ) -> Result<(), ConfigurationError>
        + Send
        + Sync,
>;

/// A unique key for a typed value in transaction metadata.
pub struct AnnotationType<T> {
    id: Arc<()>,
    validation: Option<Validator>,
    marker: PhantomData<fn() -> T>,
}

impl<T> AnnotationType<T> {
    pub fn new() -> Self {
        Self {
            id: Arc::new(()),
            validation: None,
            marker: PhantomData,
        }
    }
}

impl<T: Send + Sync + 'static> AnnotationType<T> {
    pub(crate) fn first_value<'a>(&self, annotations: &'a [Annotation]) -> Option<&'a T> {
        annotations
            .iter()
            .find(|a| Arc::ptr_eq(&a.id, &self.id))?
            .get(self)
    }

    /// Define an annotation whose values can reject a transaction. The validator
    /// receives the annotation, transaction, start state, and validation phase.
    pub fn with_validation(
        validate: impl Fn(
            &T,
            &Transaction,
            StateContext<'_>,
            TransactionValidation<'_>,
        ) -> Result<(), ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            validation: Some(Arc::new(move |value, transaction, start, phase| {
                validate(
                    value
                        .downcast_ref()
                        .ok_or(ConfigurationError::InvalidValueType)?,
                    transaction,
                    start,
                    phase,
                )
            })),
            ..Self::new()
        }
    }

    pub fn of(&self, value: T) -> Annotation {
        self.of_arc(Arc::new(value))
    }

    /// Attach a shared value without changing its allocation identity.
    pub fn of_arc(&self, value: Arc<T>) -> Annotation {
        Annotation {
            id: self.id.clone(),
            value,
            validation: self.validation.clone(),
        }
    }
}

impl<T> Default for AnnotationType<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Clone for AnnotationType<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            validation: self.validation.clone(),
            marker: PhantomData,
        }
    }
}

/// A typed value associated with a transaction as a whole.
#[derive(Clone)]
pub struct Annotation {
    id: Arc<()>,
    value: Value,
    validation: Option<Validator>,
}

impl Annotation {
    /// Attach an explicit stock user event in exact UTF-16 units. This includes
    /// an empty name. Well-formed labels also support the ordinary `String` lookup.
    pub fn user_event_units(units: &[u16]) -> Self {
        match String::from_utf16(units) {
            Ok(label) => USER_EVENT.of(label),
            // Keep the stock key, so a later scalar label cannot take its place.
            Err(_) => Self {
                id: USER_EVENT.id.clone(),
                value: Arc::new(units.to_vec()),
                validation: None,
            },
        }
    }

    /// Read this annotation as a stock event label, without replacing lone surrogates.
    pub fn user_event_name_units(&self) -> Option<Cow<'_, [u16]>> {
        if !Arc::ptr_eq(&self.id, &USER_EVENT.id) {
            return None;
        }
        if let Some(label) = self.value.downcast_ref::<String>() {
            Some(Cow::Owned(label.encode_utf16().collect()))
        } else {
            self.value
                .downcast_ref::<Vec<u16>>()
                .map(|u| Cow::Borrowed(u.as_slice()))
        }
    }

    pub(crate) fn same_value(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.id, &other.id) && Arc::ptr_eq(&self.value, &other.value)
    }

    pub fn get<T: Send + Sync + 'static>(&self, kind: &AnnotationType<T>) -> Option<&T> {
        if Arc::ptr_eq(&self.id, &kind.id) {
            self.value.downcast_ref()
        } else {
            None
        }
    }

    pub(crate) fn has_validation(&self) -> bool {
        self.validation.is_some()
    }

    pub(crate) fn validate(
        &self,
        transaction: &Transaction,
        start: StateContext<'_>,
        phase: TransactionValidation<'_>,
    ) -> Result<(), ConfigurationError> {
        if let Some(validate) = &self.validation {
            validate(self.value.as_ref(), transaction, start, phase)?;
        }
        Ok(())
    }
}

impl fmt::Debug for Annotation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Annotation").finish_non_exhaustive()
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

type MapCallback<T> = dyn Fn(&T, &ChangeDesc) -> EffectMap<T> + Send + Sync;
struct Mapping<T>(Box<MapCallback<T>>);

trait Mapper: Send + Sync {
    fn apply(&self, value: &Value, changes: &ChangeDesc) -> Option<Value>;
}

impl<T: Send + Sync + 'static> Mapper for Mapping<T> {
    fn apply(&self, value: &Value, changes: &ChangeDesc) -> Option<Value> {
        match (self.0)(value.downcast_ref::<T>()?, changes) {
            EffectMap::Keep => Some(value.clone()),
            EffectMap::Replace(new) => Some(Arc::new(new)),
            EffectMap::Drop => None,
        }
    }
}

/// A unique key for an effect with an optional rule for mapping its positions.
pub struct StateEffectType<T> {
    key: AnnotationType<T>,
    mapper: Option<Arc<Mapping<T>>>,
}

impl<T: Send + Sync + 'static> StateEffectType<T> {
    /// Define an effect that does not change when it is mapped.
    pub fn new() -> Self {
        Self {
            key: AnnotationType::new(),
            mapper: None,
        }
    }

    /// Define a non-positional effect whose values can reject a transaction.
    /// See [`AnnotationType::with_validation`] for the validator arguments.
    pub fn with_validation(
        validate: impl Fn(
            &T,
            &Transaction,
            StateContext<'_>,
            TransactionValidation<'_>,
        ) -> Result<(), ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            key: AnnotationType::with_validation(validate),
            mapper: None,
        }
    }

    /// Define a positional effect. Return `None` to discard it.
    pub fn with_mapping(
        map: impl Fn(&T, &ChangeDesc) -> Option<T> + Send + Sync + 'static,
    ) -> Self {
        Self::with_mapping_result(move |value, changes| {
            map(value, changes).map_or(EffectMap::Drop, EffectMap::Replace)
        })
    }

    /// Define a mapper that can preserve the original effect's identity.
    pub fn with_mapping_result(
        map: impl Fn(&T, &ChangeDesc) -> EffectMap<T> + Send + Sync + 'static,
    ) -> Self {
        Self {
            key: AnnotationType::new(),
            mapper: Some(Arc::new(Mapping(Box::new(map)))),
        }
    }

    /// Run the type's mapping rule without constructing an effect.
    pub fn map_value(&self, value: &T, changes: &ChangeDesc) -> EffectMap<T> {
        self.mapper
            .as_ref()
            .map_or(EffectMap::Keep, |m| (m.0)(value, changes))
    }

    pub fn of(&self, value: T) -> StateEffect {
        StateEffect {
            annotation: self.key.of(value),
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

/// A transaction effect with a typed value and optional position mapping.
#[derive(Clone)]
pub struct StateEffect {
    annotation: Annotation,
    mapper: Option<Arc<dyn Mapper>>,
}

impl StateEffect {
    pub fn get<T: Send + Sync + 'static>(&self, kind: &StateEffectType<T>) -> Option<&T> {
        self.annotation.get(&kind.key)
    }

    pub fn map(&self, changes: &ChangeDesc) -> Option<Self> {
        let Some(map) = &self.mapper else {
            return Some(self.clone());
        };
        let value = map.apply(&self.annotation.value, changes)?;
        Some(Self {
            annotation: Annotation {
                id: self.annotation.id.clone(),
                value,
                validation: self.annotation.validation.clone(),
            },
            mapper: self.mapper.clone(),
        })
    }

    pub(crate) fn has_validation(&self) -> bool {
        self.annotation.has_validation()
    }

    pub(crate) fn validate(
        &self,
        transaction: &Transaction,
        start: StateContext<'_>,
        phase: TransactionValidation<'_>,
    ) -> Result<(), ConfigurationError> {
        self.annotation.validate(transaction, start, phase)
    }

    /// Check whether both effects share the same type and value allocation.
    pub fn same_value(&self, other: &Self) -> bool {
        self.annotation.same_value(&other.annotation)
    }

    /// Map effects in order and omit those discarded by their mapping rules.
    /// Call each rule even for an empty change description.
    pub fn map_all(effects: &[Self], changes: &ChangeDesc) -> Vec<Self> {
        effects
            .iter()
            .filter_map(|effect| effect.map(changes))
            .collect()
    }
}

impl fmt::Debug for StateEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StateEffect").finish_non_exhaustive()
    }
}
