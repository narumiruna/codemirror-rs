//! Typed fields and their shared value resolver for lossless states.

use std::{
    any::TypeId,
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    fmt,
    num::NonZeroUsize,
    ops::Deref,
    sync::Arc,
};

use crate::{
    ConfigurationError, StateFieldReader,
    field_value::{Compare, Key, Value, from_value, update_value},
};

use super::{
    ChangeDesc, ChangeSet, EditorSelection, EditorState, Extension, FacetReader, READ_ONLY,
    StateConfig, TAB_SIZE, Text, TransactionPlan,
};

mod facet_values;

trait Values {
    fn get(&self, key: Key) -> Result<Option<Value>, ConfigurationError>;
}

/// A read-only view of a lossless state during field evaluation.
#[derive(Clone, Copy)]
pub struct StateContext<'a> {
    text: &'a Text,
    selection: &'a EditorSelection,
    config: &'a StateConfig,
    values: &'a dyn Values,
}

/// Resolved read-only state data. A snapshot does not run transaction hooks
/// or recompute registered values.
#[derive(Clone, Debug)]
pub struct ResolvedState {
    text: Text,
    selection: EditorSelection,
    config: StateConfig,
    values: FieldValues,
}

impl ResolvedState {
    pub fn context(&self) -> StateContext<'_> {
        StateContext {
            text: &self.text,
            selection: &self.selection,
            config: &self.config,
            values: &self.values,
        }
    }
}

impl EditorState {
    /// Retain the document, selection, policies, fields, and facet outputs,
    /// omitting values whose concrete type is `T`. This lets an extension
    /// keep a read-only result without retaining its own field value.
    /// A custom value must not embed a reference back to its owning snapshot.
    pub fn capture_without<T: Send + Sync + 'static>(&self) -> ResolvedState {
        let config = self.config();
        let values = self.0.fields.0.as_ref().map(|values| {
            Arc::new(
                config
                    .fields
                    .iter()
                    .map(FieldRegistration::key)
                    .chain(config.facets.keys().copied())
                    .filter_map(|key| {
                        values
                            .get(&key)
                            .filter(|value| (**value).as_ref().type_id() != TypeId::of::<T>())
                            .map(|value| (key, value.clone()))
                    })
                    .collect(),
            )
        });
        ResolvedState {
            text: self.text().clone(),
            selection: self.selection().clone(),
            config: config.clone(),
            values: FieldValues(values),
        }
    }
}

impl StateContext<'_> {
    pub fn text(&self) -> &Text {
        self.text
    }

    pub fn selection(&self) -> &EditorSelection {
        self.selection
    }

    /// Read the effective command policy. During resolution, a cycle is an error.
    pub fn read_only(&self) -> Result<bool, ConfigurationError> {
        self.facet(&READ_ONLY).map(|policy| *policy)
    }

    /// Read the effective tab width. During resolution, a cycle is an error.
    pub fn tab_size(&self) -> Result<NonZeroUsize, ConfigurationError> {
        self.facet(&TAB_SIZE).map(|columns| *columns)
    }

    /// The configured separator, with an empty slice for the default policy.
    pub fn line_separator(&self) -> &[u16] {
        self.config.line_separator()
    }

    /// Distinguish an absent separator from an explicit empty value.
    pub fn configured_line_separator(&self) -> Option<&[u16]> {
        self.config.configured_line_separator()
    }

    /// The effective output separator. This defaults to LF.
    pub fn line_break(&self) -> &[u16] {
        self.config.line_break()
    }

    /// Whether this configuration permits multiple ranges. On a
    /// reconfigured transaction the accepted selection can still reflect
    /// the starting policy.
    pub fn allow_multiple_selections(&self) -> bool {
        self.config.allow_multiple_selections()
    }

    /// Translate a unit phrase. See [`EditorState::phrase`].
    pub fn phrase(&self, phrase: &[u16], insert: &[&[u16]]) -> Vec<u16> {
        super::phrases::expand(&self.config.phrases, phrase, insert)
    }

    /// Read a field by definition identity. An unregistered field returns
    /// `None`. A dependency on a field that is already computing is an error.
    pub fn field<T: Send + Sync + 'static>(
        &self,
        field: &StateFieldReader<T>,
    ) -> Result<Option<Arc<T>>, ConfigurationError> {
        self.values.get(field.key)?.map(from_value).transpose()
    }

    /// Read a facet output, or its cached default when no provider is active.
    pub fn facet<T: Send + Sync + 'static>(
        &self,
        facet: &FacetReader<T>,
    ) -> Result<Arc<T>, ConfigurationError> {
        match self.values.get(facet.key)? {
            Some(value) => from_value(value),
            None => Ok(facet.default.clone()),
        }
    }
}

/// Opaque identity for one evaluation of a transaction candidate.
/// Retaining it does not retain the resolver or any state data.
#[derive(Clone, Debug)]
pub struct CandidateIdentity(Arc<()>);

/// The starting snapshot, result context, and accepted plan for a field update.
pub struct StateUpdate<'a> {
    start: &'a EditorState,
    state: StateContext<'a>,
    transaction: &'a TransactionPlan,
    inverse: &'a ChangeSet,
    candidate: &'a OnceCell<CandidateIdentity>,
}

impl StateUpdate<'_> {
    pub fn start(&self) -> &EditorState {
        self.start
    }

    /// The result with the starting state's selection policy applied. Reading
    /// a dependent field here computes that field's result on demand.
    pub fn state(&self) -> &StateContext<'_> {
        &self.state
    }

    /// The plan for the candidate being evaluated. A hook can later replace
    /// that candidate or extend its metadata.
    pub fn transaction(&self) -> &TransactionPlan {
        self.transaction
    }

    pub fn changes(&self) -> &ChangeDesc {
        self.transaction.changes.desc()
    }

    /// The text changes that invert this candidate against its start document.
    pub fn inverse(&self) -> &ChangeSet {
        self.inverse
    }

    /// Retain this candidate's identity without retaining either state.
    /// All field updates in this evaluation share the same identity. A new
    /// evaluation gets a different identity, even for the same plan.
    pub fn candidate_identity(&self) -> CandidateIdentity {
        self.candidate
            .get_or_init(|| CandidateIdentity(Arc::new(())))
            .clone()
    }

    /// Test whether the identity belongs to this evaluation.
    pub fn is_candidate(&self, identity: &CandidateIdentity) -> bool {
        self.candidate
            .get()
            .is_some_and(|candidate| Arc::ptr_eq(&candidate.0, &identity.0))
    }
}

type Create = dyn Fn(&StateContext<'_>) -> Result<Value, ConfigurationError> + Send + Sync;
type Update = dyn Fn(Value, &StateUpdate<'_>) -> Result<Value, ConfigurationError> + Send + Sync;
type FieldObserver<T> = dyn Fn(&T, Option<&T>, &EditorState, &EditorState) -> Result<(), ConfigurationError>
    + Send
    + Sync;

fn erase_observer<T: 'static>(observe: Box<FieldObserver<T>>) -> Box<FieldObserver<Value>> {
    fn typed<T: 'static>(value: &Value) -> Result<&T, ConfigurationError> {
        value
            .downcast_ref::<T>()
            .ok_or(ConfigurationError::InvalidValueType)
    }
    Box::new(move |value, previous, start, result| {
        observe(
            typed(value)?,
            previous.map(typed::<T>).transpose()?,
            start,
            result,
        )
    })
}

struct Definition {
    key: Key,
    create: Box<Create>,
    update: Box<Update>,
    provides: Option<Extension>,
    after_resolve: Option<Box<FieldObserver<Value>>>,
    after_update: Option<Box<FieldObserver<Value>>>,
}

type Provide<T> = dyn FnOnce(StateFieldReader<T>) -> Extension;

/// Options for a typed unit field. By default, updates compare by value identity.
pub struct StateFieldOptions<T> {
    compare: Option<Box<Compare<T>>>,
    provide: Option<Box<Provide<T>>>,
    after_resolve: Option<Box<FieldObserver<T>>>,
    after_update: Option<Box<FieldObserver<T>>>,
}

impl<T> Default for StateFieldOptions<T> {
    fn default() -> Self {
        Self {
            compare: None,
            provide: None,
            after_resolve: None,
            after_update: None,
        }
    }
}

impl<T> StateFieldOptions<T> {
    /// Retain the previous allocation when the comparator returns `true`
    /// for the previous value and the result of the update, in that order.
    pub fn compare(mut self, compare: impl Fn(&T, &T) -> bool + Send + Sync + 'static) -> Self {
        self.compare = Some(Box::new(compare));
        self
    }

    /// Build an extension once at definition. Installing the field enables
    /// that extension at the field's effective precedence. The callback
    /// receives a reader so the extension can depend on the field.
    pub fn provide(
        mut self,
        build: impl FnOnce(StateFieldReader<T>) -> Extension + 'static,
    ) -> Self {
        self.provide = Some(Box::new(build));
        self
    }

    /// Finish constructing a field after all candidate values have resolved,
    /// before a hook can read the result. The second argument is the value
    /// in the starting state, or `None` if the transaction installs the field.
    /// This runs once per evaluated candidate, which can be discarded. Do not
    /// notify external observers or modify previously published field values.
    pub fn after_resolve(
        mut self,
        finish: impl Fn(&T, Option<&T>, &EditorState, &EditorState) -> Result<(), ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.after_resolve = Some(Box::new(finish));
        self
    }

    /// Observe the resulting field after all result fields and facets have
    /// resolved. The second argument is the value in the actual starting
    /// state, or `None` when this transaction installs the field. The callback
    /// runs only when applying the final candidate, not on construction,
    /// intermediate reconfiguration, or a hook's speculative state read.
    /// It must not modify any previously published value.
    pub fn after_update(
        mut self,
        notify: impl Fn(&T, Option<&T>, &EditorState, &EditorState) -> Result<(), ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.after_update = Some(Box::new(notify));
        self
    }
}

/// A typed value computed at initialization and for each evaluated candidate.
/// Register the field with [`super::StateConfig::with_field`].
///
/// Create and update callbacks can run before a candidate is accepted. Do not
/// mutate published field values or external state from these callbacks. A
/// later field can reject the candidate, or a hook can replace it.
pub struct StateField<T> {
    definition: Arc<Definition>,
    reader: StateFieldReader<T>,
}

impl<T> Clone for StateField<T> {
    fn clone(&self) -> Self {
        Self {
            definition: self.definition.clone(),
            reader: self.reader,
        }
    }
}

impl<T> Deref for StateField<T> {
    type Target = StateFieldReader<T>;

    fn deref(&self) -> &Self::Target {
        &self.reader
    }
}

impl<T> StateField<T> {
    /// Read this field without owning its definition or callbacks.
    pub fn reader(&self) -> StateFieldReader<T> {
        self.reader
    }
}

impl<T: Send + Sync + 'static> StateField<T> {
    pub fn new(
        create: impl Fn(&StateContext<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
        update: impl Fn(&T, &StateUpdate<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
    ) -> Self {
        Self::define(create, update, StateFieldOptions::default())
    }

    /// Define a field that can retain its previous value with a comparator.
    pub fn define(
        create: impl Fn(&StateContext<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
        update: impl Fn(&T, &StateUpdate<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
        options: StateFieldOptions<T>,
    ) -> Self {
        Self::define_shared(
            move |state| create(state).map(Arc::new),
            move |previous, update_context| update(previous, update_context).map(Arc::new),
            options,
        )
    }

    /// Define callbacks that return shared values. An update can return a
    /// clone of the previous `Arc` without a comparator.
    pub fn define_shared(
        create: impl Fn(&StateContext<'_>) -> Result<Arc<T>, ConfigurationError> + Send + Sync + 'static,
        update: impl Fn(&Arc<T>, &StateUpdate<'_>) -> Result<Arc<T>, ConfigurationError>
        + Send
        + Sync
        + 'static,
        options: StateFieldOptions<T>,
    ) -> Self {
        let reader = StateFieldReader::new();
        let provides = options.provide.map(|provide| provide(reader));
        Self {
            definition: Arc::new(Definition {
                key: reader.key,
                provides,
                after_resolve: options.after_resolve.map(erase_observer),
                after_update: options.after_update.map(erase_observer),
                create: Box::new(move |state| Ok(create(state)?)),
                update: Box::new(move |previous, context| {
                    update_value(
                        previous,
                        |old| update(old, context),
                        options.compare.as_deref(),
                    )
                    .map(|(value, _)| value)
                }),
            }),
            reader,
        }
    }

    /// Register this field with a custom initializer instead of its create
    /// callback. The first custom initializer for the same field wins.
    /// Reusing this registration in a replacement config does not reset the
    /// field. A different effective initializer resets it before the update;
    /// removing an initializer does not reset a surviving field.
    pub fn init(
        &self,
        create: impl Fn(&StateContext<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
    ) -> FieldRegistration {
        FieldRegistration {
            definition: self.definition.clone(),
            init: Some(Arc::new(move |state| Ok(Arc::new(create(state)?)))),
        }
    }
}

/// A unit field registration, with an optional custom initializer.
#[derive(Clone)]
pub struct FieldRegistration {
    definition: Arc<Definition>,
    init: Option<Arc<Create>>,
}

impl<T> From<&StateField<T>> for FieldRegistration {
    fn from(field: &StateField<T>) -> Self {
        Self {
            definition: field.definition.clone(),
            init: None,
        }
    }
}

impl From<FieldRegistration> for Extension {
    fn from(registration: FieldRegistration) -> Self {
        Extension::field(registration)
    }
}

impl<T> From<&StateField<T>> for Extension {
    fn from(field: &StateField<T>) -> Self {
        FieldRegistration::from(field).into()
    }
}

impl FieldRegistration {
    pub(super) fn provides(&self) -> Option<&Extension> {
        self.definition.provides.as_ref()
    }

    pub(super) fn registrations(&self) -> (Self, Option<Self>) {
        let field = Self {
            definition: self.definition.clone(),
            init: None,
        };
        (field, self.init.is_some().then(|| self.clone()))
    }

    pub(super) fn register(self, fields: &mut Vec<Self>) {
        if let Some(existing) = fields.iter_mut().find(|field| field.key() == self.key()) {
            if existing.init.is_none() {
                existing.init = self.init;
            }
        } else {
            fields.push(self);
        }
    }

    pub(super) fn key(&self) -> Key {
        self.definition.key
    }

    fn create(&self, state: &StateContext<'_>) -> Result<Value, ConfigurationError> {
        (self.init.as_deref().unwrap_or(&*self.definition.create))(state)
    }
}

impl fmt::Debug for FieldRegistration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldRegistration")
            .field("key", &self.key())
            .field("custom_init", &self.init.is_some())
            .finish()
    }
}

impl PartialEq for FieldRegistration {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
            && match (&self.init, &other.init) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}

impl Eq for FieldRegistration {}

/// Owned field values are independent of the temporary resolver.
#[derive(Clone, Default)]
pub(super) struct FieldValues(Option<Arc<HashMap<Key, Value>>>);

impl FieldValues {
    fn lookup(&self, key: Key) -> Option<Value> {
        self.0.as_ref().and_then(|values| values.get(&key)).cloned()
    }

    pub(super) fn context<'a>(&'a self, state: &'a EditorState) -> StateContext<'a> {
        StateContext {
            text: state.text(),
            selection: state.selection(),
            config: state.config(),
            values: self,
        }
    }

    pub(super) fn create(state: &EditorState) -> Result<Self, ConfigurationError> {
        Self::evaluate(state.config(), state, Evaluation::Create)
    }

    pub(super) fn reconfigure(
        start: &EditorState,
        config: &StateConfig,
    ) -> Result<Self, ConfigurationError> {
        Self::evaluate(config, start, Evaluation::Reconfigure(start))
    }

    pub(super) fn update(
        &self,
        start: &EditorState,
        state: &EditorState,
        plan: &TransactionPlan,
        inverse: &ChangeSet,
    ) -> Result<Self, ConfigurationError> {
        Self::evaluate(
            state.config(),
            state,
            Evaluation::Update {
                start,
                previous: self,
                plan,
                inverse,
            },
        )
    }

    pub(super) fn notify_resolved(
        &self,
        start: &EditorState,
        state: &EditorState,
    ) -> Result<(), ConfigurationError> {
        self.notify(start, state, |field| field.after_resolve.as_deref())
    }

    pub(super) fn notify_update(
        &self,
        start: &EditorState,
        state: &EditorState,
    ) -> Result<(), ConfigurationError> {
        self.notify(start, state, |field| field.after_update.as_deref())
    }

    fn notify(
        &self,
        start: &EditorState,
        state: &EditorState,
        select: impl Fn(&Definition) -> Option<&FieldObserver<Value>>,
    ) -> Result<(), ConfigurationError> {
        for field in &state.config().fields {
            if let Some(notify) = select(&field.definition) {
                let value = self
                    .lookup(field.key())
                    .ok_or(ConfigurationError::MissingField)?;
                let previous = start.0.fields.lookup(field.key());
                notify(&value, previous.as_ref(), start, state)?;
            }
        }
        Ok(())
    }

    fn evaluate(
        config: &StateConfig,
        document: &EditorState,
        evaluation: Evaluation<'_>,
    ) -> Result<Self, ConfigurationError> {
        if config.fields.is_empty() && config.facets.is_empty() {
            return Ok(Self::default());
        }
        let resolver = Resolver {
            config,
            document,
            evaluation,
            candidate: OnceCell::new(),
            values: RefCell::new(HashMap::new()),
            visiting: RefCell::new(HashSet::new()),
        };
        for facet in config.facets.values().filter(|facet| facet.is_static()) {
            resolver.resolve_facet(facet)?;
        }
        for field in &config.fields {
            resolver.resolve(field)?;
        }
        for facet in config.facets.values().filter(|facet| !facet.is_static()) {
            resolver.resolve_facet(facet)?;
        }
        Ok(Self(Some(Arc::new(resolver.values.into_inner()))))
    }
}

impl fmt::Debug for FieldValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldValues")
            .field("len", &self.0.as_ref().map_or(0, |values| values.len()))
            .finish()
    }
}

impl PartialEq for FieldValues {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                Arc::ptr_eq(a, b)
                    || (a.len() == b.len()
                        && a.iter().all(|(key, value)| {
                            b.get(key).is_some_and(|other| Arc::ptr_eq(value, other))
                        }))
            }
            _ => false,
        }
    }
}

impl Eq for FieldValues {}

impl Values for FieldValues {
    fn get(&self, key: Key) -> Result<Option<Value>, ConfigurationError> {
        Ok(self.lookup(key))
    }
}

enum Evaluation<'a> {
    Create,
    Reconfigure(&'a EditorState),
    Update {
        start: &'a EditorState,
        previous: &'a FieldValues,
        plan: &'a TransactionPlan,
        inverse: &'a ChangeSet,
    },
}

struct Resolver<'a> {
    config: &'a StateConfig,
    document: &'a EditorState,
    evaluation: Evaluation<'a>,
    candidate: OnceCell<CandidateIdentity>,
    values: RefCell<HashMap<Key, Value>>,
    visiting: RefCell<HashSet<Key>>,
}

impl Resolver<'_> {
    fn context(&self) -> StateContext<'_> {
        StateContext {
            text: self.document.text(),
            selection: self.document.selection(),
            config: self.config,
            values: self,
        }
    }

    fn resolve(&self, field: &FieldRegistration) -> Result<Value, ConfigurationError> {
        let key = field.key();
        self.resolve_value(key, || {
            let state = self.context();
            match self.evaluation {
                Evaluation::Reconfigure(start)
                    if field.init.is_none() || start.config().fields.contains(field) =>
                {
                    start
                        .0
                        .fields
                        .lookup(key)
                        .map_or_else(|| field.create(&state), Ok)
                }
                Evaluation::Create | Evaluation::Reconfigure(_) => field.create(&state),
                Evaluation::Update {
                    start,
                    previous,
                    plan,
                    inverse,
                } => previous
                    .lookup(key)
                    .ok_or(ConfigurationError::MissingField)
                    .and_then(|value| {
                        (field.definition.update)(
                            value,
                            &StateUpdate {
                                start,
                                state,
                                transaction: plan,
                                inverse,
                                candidate: &self.candidate,
                            },
                        )
                    }),
            }
        })
    }

    fn resolve_value(
        &self,
        key: Key,
        compute: impl FnOnce() -> Result<Value, ConfigurationError>,
    ) -> Result<Value, ConfigurationError> {
        if let Some(value) = self.values.borrow().get(&key) {
            return Ok(value.clone());
        }
        if !self.visiting.borrow_mut().insert(key) {
            return Err(ConfigurationError::DependencyCycle);
        }
        let value = compute();
        self.visiting.borrow_mut().remove(&key);
        let value = value?;
        self.values.borrow_mut().insert(key, value.clone());
        Ok(value)
    }
}

impl Values for Resolver<'_> {
    fn get(&self, key: Key) -> Result<Option<Value>, ConfigurationError> {
        if let Some(facet) = self.config.facets.get(&key) {
            return self.resolve_facet(facet).map(Some);
        }
        self.config
            .fields
            .iter()
            .find(|field| field.key() == key)
            .map(|field| self.resolve(field))
            .transpose()
    }
}
