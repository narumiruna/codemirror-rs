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
    field_value::{Compare, Key, Value, default_owned_compare, from_value, update_value},
};

use super::{
    ChangeDesc, ChangeSet, EditorSelection, EditorState, Extension, FacetReader, READ_ONLY,
    StateConfig, TAB_SIZE, Text, TransactionPlan,
};

mod facet_values;
mod geometry;
mod selection_view;
use super::numeric;
pub(super) use geometry::{Geometry, ReadContext, UpdateContext};
pub use selection_view::{SelectionRanges, SelectionView};

pub(super) trait Values {
    fn get(&self, key: Key) -> Result<Option<Value>, ConfigurationError>;
}

/// A read-only view of a lossless state during field or facet evaluation.
#[derive(Clone, Copy)]
pub struct StateContext<'a, S = &'a dyn SelectionView> {
    text: geometry::Document<'a>,
    selection: S,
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
            text: geometry::Document::Unit(&self.text),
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

/// Selection visible during candidate evaluation, before checked editor adoption.
#[derive(Clone, Copy, Debug)]
pub enum CandidateSelection<'a> {
    Checked(&'a EditorSelection),
    Numeric(&'a super::numeric::EditorSelection),
}

impl<'a> CandidateSelection<'a> {
    pub fn checked(self) -> Result<&'a EditorSelection, ConfigurationError> {
        match self {
            Self::Checked(s) => Ok(s),
            Self::Numeric(_) => Err(ConfigurationError::InvalidFieldData),
        }
    }
    /// Read the actual head without manufacturing a primary or truncating its offset.
    pub fn main_head_number(self) -> Result<f64, ConfigurationError> {
        match self {
            Self::Checked(s) => Ok(s.main().head() as f64),
            Self::Numeric(s) => s
                .main()
                .map(|r| r.head())
                .ok_or(ConfigurationError::InvalidFieldData),
        }
    }
    pub fn as_numeric(self) -> std::borrow::Cow<'a, super::numeric::EditorSelection> {
        match self {
            Self::Checked(s) => std::borrow::Cow::Owned(s.into()),
            Self::Numeric(s) => std::borrow::Cow::Borrowed(s),
        }
    }
}

impl<'a> StateContext<'a, CandidateSelection<'a>> {
    pub(super) fn with_view<T>(
        &self,
        f: impl FnOnce(&StateContext<'_>) -> Result<T, ConfigurationError>,
    ) -> Result<T, ConfigurationError> {
        selection_view::with_view(self.selection, |s| f(&self.with_selection(s)))
    }
}

impl<'a, S: Copy> StateContext<'a, S> {
    fn with_selection<T>(&self, selection: T) -> StateContext<'a, T> {
        StateContext {
            text: self.text,
            selection,
            config: self.config,
            values: self.values,
        }
    }
    pub fn text(&self) -> &Text {
        self.text.checked()
    }

    pub fn selection(&self) -> S {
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
pub struct StateUpdate<'a, S = &'a dyn SelectionView> {
    inputs: &'a geometry::Inputs<'a>,
    state: StateContext<'a, S>,
    candidate: &'a OnceCell<CandidateIdentity>,
}

/// Field update that also accepts unadoptable Number geometry.
pub type CandidateUpdate<'a> = StateUpdate<'a, CandidateSelection<'a>>;

impl<'a, S: Copy> StateUpdate<'a, S> {
    pub fn start(&self) -> &EditorState {
        self.inputs.start()
    }

    /// Number source when this candidate cannot use the checked engine. Read
    /// its selection and facets directly instead of requiring a projection.
    pub fn number_start(&self) -> Option<&super::numeric::EditorState> {
        match self.inputs {
            geometry::Inputs::Number { start, .. } => Some(start),
            geometry::Inputs::Unit { .. } => None,
        }
    }

    /// The result with the starting state's selection policy applied. Reading
    /// a dependent field here computes that field's result on demand.
    pub fn state(&self) -> &StateContext<'a, S> {
        &self.state
    }

    /// The plan for the candidate being evaluated. A hook can later replace
    /// that candidate or extend its metadata.
    pub fn transaction(&self) -> &TransactionPlan {
        self.inputs.plan()
    }

    pub fn changes(&self) -> &ChangeDesc {
        self.transaction().changes.desc()
    }

    /// The text changes that invert this candidate against its start document.
    pub fn inverse(&self) -> &ChangeSet {
        self.inputs.inverse()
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

type Create = dyn Fn(&ReadContext<'_>) -> Result<Value, ConfigurationError> + Send + Sync;
type Update =
    dyn Fn(Value, &UpdateContext<'_>) -> Result<(Value, bool), ConfigurationError> + Send + Sync;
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

/// Options for a typed unit field. By default, scalars compare by value and other values by allocation identity.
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
    pub(super) fn for_owned_values(mut self) -> Self
    where
        T: 'static,
    {
        default_owned_compare(&mut self.compare);
        self
    }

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

    /// Define a field with options. By default, native scalars compare by value.
    pub fn define(
        create: impl Fn(&StateContext<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
        update: impl Fn(&T, &StateUpdate<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
        options: StateFieldOptions<T>,
    ) -> Self {
        Self::define_shared(
            move |state| create(state).map(Arc::new),
            move |previous, update_context| update(previous, update_context).map(Arc::new),
            options.for_owned_values(),
        )
    }

    /// Define a field whose callbacks return shared values. Without a custom
    /// comparator, two values compare equal only if they share an allocation.
    pub fn define_shared(
        create: impl Fn(&StateContext<'_>) -> Result<Arc<T>, ConfigurationError> + Send + Sync + 'static,
        update: impl Fn(&Arc<T>, &StateUpdate<'_>) -> Result<Arc<T>, ConfigurationError>
        + Send
        + Sync
        + 'static,
        options: StateFieldOptions<T>,
    ) -> Self {
        Self::define_candidate_shared(
            create,
            move |previous, tr| {
                tr.state.with_view(|state| {
                    update(
                        previous,
                        &StateUpdate {
                            state: *state,
                            inputs: tr.inputs,
                            candidate: tr.candidate,
                        },
                    )
                })
            },
            options,
        )
    }

    /// Define a field that can evaluate proposals without requiring checked selection geometry.
    pub fn define_candidate_shared(
        create: impl Fn(&StateContext<'_>) -> Result<Arc<T>, ConfigurationError> + Send + Sync + 'static,
        update: impl Fn(&Arc<T>, &CandidateUpdate<'_>) -> Result<Arc<T>, ConfigurationError>
        + Send
        + Sync
        + 'static,
        options: StateFieldOptions<T>,
    ) -> Self {
        Self::define_resolved(
            move |s| s.with_candidate(|s| s.with_view(&create)),
            move |old, tr| tr.with_candidate(|tr| update(old, tr)),
            options,
        )
    }

    pub(super) fn define_resolved(
        create: impl Fn(&ReadContext<'_>) -> Result<Arc<T>, ConfigurationError> + Send + Sync + 'static,
        update: impl Fn(&Arc<T>, &UpdateContext<'_>) -> Result<Arc<T>, ConfigurationError>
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
        self.init_resolved(move |s| s.with_candidate(|s| s.with_view(&create)))
    }
    pub(super) fn init_resolved(
        &self,
        create: impl Fn(&ReadContext<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
    ) -> FieldRegistration {
        FieldRegistration {
            definition: self.definition.clone(),
            init: Some(Arc::new(move |s| Ok(Arc::new(create(s)?) as Value))),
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
    pub(super) fn requires_checked_observer(&self) -> bool {
        self.definition.after_update.is_some() || self.definition.after_resolve.is_some()
    }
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

    fn create(&self, state: &ReadContext<'_>) -> Result<Value, ConfigurationError> {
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
    pub(super) fn field_ref<T: Send + Sync + 'static>(
        &self,
        reader: &StateFieldReader<T>,
    ) -> Option<&T> {
        self.0.as_ref()?.get(&reader.key)?.downcast_ref()
    }

    fn lookup(&self, key: Key) -> Option<Value> {
        self.0.as_ref().and_then(|values| values.get(&key)).cloned()
    }

    pub(super) fn context<'a>(&'a self, state: &'a EditorState) -> StateContext<'a> {
        StateContext {
            text: geometry::Document::Unit(state.text()),
            selection: state.selection(),
            config: state.config(),
            values: self,
        }
    }

    pub(super) fn candidate_context<'a>(
        &'a self,
        text: &'a Text,
        selection: CandidateSelection<'a>,
        config: &'a StateConfig,
    ) -> StateContext<'a, CandidateSelection<'a>> {
        StateContext {
            text: geometry::Document::Unit(text),
            selection,
            config,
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
        Self::evaluate(
            config,
            start,
            Evaluation::Reconfigure(start.config(), &start.0.fields),
        )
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
        Self::evaluate_document(
            config,
            document.text(),
            CandidateSelection::Checked(document.selection()),
            evaluation,
        )
    }

    pub(super) fn update_numeric(
        &self,
        start: &EditorState,
        text: &Text,
        config: &StateConfig,
        selection: &super::numeric::EditorSelection,
        plan: &TransactionPlan,
        inverse: &ChangeSet,
    ) -> Result<Self, ConfigurationError> {
        let fields = Self::evaluate_document(
            config,
            text,
            CandidateSelection::Numeric(selection),
            Evaluation::Update {
                start,
                previous: self,
                plan,
                inverse,
            },
        )?;
        if config
            .fields
            .iter()
            .any(|f| f.definition.after_resolve.is_some())
        {
            return Err(ConfigurationError::InvalidFieldData);
        }
        Ok(fields)
    }

    fn evaluate_document(
        config: &StateConfig,
        text: &Text,
        selection: CandidateSelection<'_>,
        evaluation: Evaluation<'_>,
    ) -> Result<Self, ConfigurationError> {
        Self::resolve_geometry(config, Geometry::Unit(text, selection), evaluation)
    }

    pub(super) fn resolve_geometry(
        config: &StateConfig,
        geometry: Geometry<'_>,
        evaluation: Evaluation<'_>,
    ) -> Result<Self, ConfigurationError> {
        if config.fields.is_empty() && config.facets.is_empty() {
            return Ok(Self::default());
        }
        let resolver = Resolver {
            config,
            geometry,
            evaluation,
            candidate: OnceCell::new(),
            values: RefCell::new(HashMap::new()),
            visiting: RefCell::new(HashSet::new()),
            changed_fields: RefCell::new(HashSet::new()),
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

pub(super) enum Evaluation<'a> {
    Create,
    Reconfigure(&'a StateConfig, &'a FieldValues),
    NumberUpdate {
        start: &'a numeric::EditorState,
        previous: &'a FieldValues,
        plan: &'a numeric::TransactionPlan,
        proposed: &'a numeric::EditorSelection,
    },
    Update {
        start: &'a EditorState,
        previous: &'a FieldValues,
        plan: &'a TransactionPlan,
        inverse: &'a ChangeSet,
    },
}

struct Resolver<'a> {
    config: &'a StateConfig,
    geometry: Geometry<'a>,
    evaluation: Evaluation<'a>,
    candidate: OnceCell<CandidateIdentity>,
    values: RefCell<HashMap<Key, Value>>,
    visiting: RefCell<HashSet<Key>>,
    changed_fields: RefCell<HashSet<Key>>,
}

impl Resolver<'_> {
    fn context(&self) -> ReadContext<'_> {
        ReadContext {
            geometry: self.geometry,
            config: self.config,
            values: self,
        }
    }

    fn resolve(&self, field: &FieldRegistration) -> Result<Value, ConfigurationError> {
        let key = field.key();
        self.resolve_value(key, || match self.evaluation {
            Evaluation::Reconfigure(config, values)
                if field.init.is_none() || config.fields.contains(field) =>
            {
                values
                    .lookup(key)
                    .map_or_else(|| field.create(&self.context()), Ok)
            }
            Evaluation::Create | Evaluation::Reconfigure(..) => field.create(&self.context()),
            Evaluation::NumberUpdate {
                start,
                previous,
                plan,
                proposed,
            } => {
                let origin = start.context();
                self.context().with_number(|state| {
                    self.update_slot(
                        field,
                        previous,
                        &UpdateContext::Number {
                            start,
                            plan,
                            candidate: &self.candidate,
                            update: &numeric::FieldUpdate {
                                start: &origin,
                                state,
                                changes: &plan.changes,
                                new_selection: proposed,
                                effects: &plan.effects,
                                annotations: &plan.annotations,
                                scroll_into_view: plan.scroll_into_view,
                            },
                        },
                    )
                })
            }
            Evaluation::Update {
                start,
                previous,
                plan,
                inverse,
            } => self.context().with_candidate(|state| {
                self.update_slot(
                    field,
                    previous,
                    &UpdateContext::Unit(&StateUpdate {
                        inputs: &geometry::Inputs::Unit {
                            start,
                            plan,
                            inverse,
                        },
                        state: *state,
                        candidate: &self.candidate,
                    }),
                )
            }),
        })
    }

    fn update_slot(
        &self,
        field: &FieldRegistration,
        previous: &FieldValues,
        tr: &UpdateContext<'_>,
    ) -> Result<Value, ConfigurationError> {
        let key = field.key();
        let old = previous
            .lookup(key)
            .ok_or(ConfigurationError::MissingField)?;
        let (next, changed) = (field.definition.update)(old, tr)?;
        if changed {
            self.changed_fields.borrow_mut().insert(key);
        }
        Ok(next)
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
