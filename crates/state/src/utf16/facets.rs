//! Typed facet definitions and providers for lossless editor states.

use std::{
    fmt,
    marker::PhantomData,
    num::NonZeroUsize,
    ops::Deref,
    sync::{Arc, LazyLock},
};

use crate::{
    ConfigurationError, StateFieldReader,
    field_value::{Compare, Key, Value, next_key},
};

use super::{CandidateSelection, Extension, PHRASES, StateContext};

/// The first input sets the command read-only policy. Direct edits still apply.
pub static READ_ONLY: LazyLock<Facet<bool, bool>> = LazyLock::new(|| Facet::first(false));

/// The first input sets the tab width in columns. The default is four.
pub static TAB_SIZE: LazyLock<Facet<NonZeroUsize, NonZeroUsize>> =
    LazyLock::new(|| Facet::first(NonZeroUsize::new(4).unwrap()));

type Combine = dyn Fn(&[Value]) -> Result<Value, ConfigurationError> + Send + Sync;
type Equal = dyn Fn(&Value, &Value) -> bool + Send + Sync;
type Compute =
    dyn Fn(&super::fields::ReadContext<'_>) -> Result<Vec<Value>, ConfigurationError> + Send + Sync;
type Enable<'a, O> = dyn FnOnce(FacetReader<O>) -> Extension + 'a;

/// Settings for [`Facet::define`] and [`Facet::collect_with`].
pub struct FacetOptions<'a, I, O> {
    static_only: bool,
    input: Option<Box<Compare<I>>>,
    output: Option<Box<Compare<O>>>,
    enable: Option<Box<Enable<'a, O>>>,
}

impl<'a, I, O> FacetOptions<'a, I, O> {
    /// Accept only fixed inputs from [`Facet::of`], like `static: true` in CodeMirror.
    /// Methods that create computed inputs panic before declaring dependencies
    /// or creating the provider. Facets accept computed inputs by default.
    pub fn static_only(&mut self) {
        self.static_only = true;
    }

    /// Treat a new input as equal to its previously cached value.
    pub fn compare_input(&mut self, compare: impl Fn(&I, &I) -> bool + Send + Sync + 'static) {
        self.input = Some(Box::new(compare));
    }

    /// Retain a previous combined output when this callback returns true.
    pub fn compare(&mut self, compare: impl Fn(&O, &O) -> bool + Send + Sync + 'static) {
        self.output = Some(Box::new(compare));
    }

    /// Define an extension that each provider enables at default precedence.
    pub fn enables(&mut self, build: impl FnOnce(FacetReader<O>) -> Extension + 'a) {
        self.enable = Some(Box::new(build));
    }
}

/// The inputs that invalidate a computed facet provider.
#[derive(Default)]
pub struct FacetDependencies(pub(super) Vec<Dependency>);

pub(super) enum Dependency {
    Document,
    Selection,
    Field(Key),
    Facet(Key, Value),
    Stock(StockDependency),
}

pub(super) enum StockDependency {
    LineSeparator,
    MultipleSelections,
}

impl FacetDependencies {
    pub fn document(&mut self) {
        self.0.push(Dependency::Document);
    }

    /// Invalidate on a document edit or an explicit selection, even if that
    /// selection equals the saved ranges.
    pub fn selection(&mut self) {
        self.0.push(Dependency::Selection);
    }

    /// Invalidate when the configured separator changes. An explicit LF
    /// differs from the default splitting rule, even though both write LF.
    pub fn line_separator(&mut self) {
        self.0
            .push(Dependency::Stock(StockDependency::LineSeparator));
    }

    pub fn allow_multiple_selections(&mut self) {
        self.0
            .push(Dependency::Stock(StockDependency::MultipleSelections));
    }

    pub fn read_only(&mut self) {
        self.facet(&READ_ONLY);
    }

    pub fn tab_size(&mut self) {
        self.facet(&TAB_SIZE);
    }

    /// Invalidate when the ordered translation map identities change.
    pub fn phrases(&mut self) {
        self.facet(&PHRASES);
    }

    pub fn field<T>(&mut self, field: &StateFieldReader<T>) {
        self.0.push(Dependency::Field(field.key));
    }

    pub fn facet<T: Send + Sync + 'static>(&mut self, facet: &FacetReader<T>) {
        self.0
            .push(Dependency::Facet(facet.key, facet.default.clone()));
    }
}

/// A typed identity for reading a facet output without owning its providers.
pub struct FacetReader<T> {
    pub(super) key: Key,
    pub(super) default: Arc<T>,
}

impl<T> Clone for FacetReader<T> {
    fn clone(&self) -> Self {
        Self {
            key: self.key,
            default: self.default.clone(),
        }
    }
}

/// An ordered collection of inputs with a typed combined output.
pub struct Facet<I, O> {
    definition: Arc<Definition>,
    reader: FacetReader<O>,
    marker: PhantomData<fn() -> I>,
}

impl<I, O> Clone for Facet<I, O> {
    fn clone(&self) -> Self {
        Self {
            definition: self.definition.clone(),
            reader: self.reader.clone(),
            marker: PhantomData,
        }
    }
}

impl<I, O> Deref for Facet<I, O> {
    type Target = FacetReader<O>;

    fn deref(&self) -> &Self::Target {
        &self.reader
    }
}

impl<I, O> Facet<I, O> {
    pub fn reader(&self) -> FacetReader<O> {
        self.reader.clone()
    }
}

impl<I: Clone + Send + Sync + 'static> Facet<I, Vec<I>> {
    /// Collect inputs in extension order. Reuse the output when the ordered
    /// input allocations have not changed.
    pub fn collect() -> Self {
        Self::collect_with(|_| {})
    }

    // Use the input's own identity for both cached inputs and ordered outputs.
    pub(super) fn collect_by(equal: fn(&I, &I) -> bool) -> Self {
        Self::collect_with(|options| {
            options.compare_input(equal);
            options.compare(move |next, old| {
                next.len() == old.len() && next.iter().zip(old).all(|(a, b)| equal(a, b))
            });
        })
    }

    /// Collect inputs with optional comparators and enabled extensions.
    pub fn collect_with<'a>(configure: impl FnOnce(&mut FacetOptions<'a, I, Vec<I>>)) -> Self {
        Self::build(
            |inputs| inputs.iter().map(|input| (*input).clone()).collect(),
            configure,
            true,
        )
    }
}

impl<I: Send + Sync + 'static, O: Send + Sync + 'static> Facet<I, O> {
    pub fn new(combine: impl Fn(&[&I]) -> O + Send + Sync + 'static) -> Self {
        Self::define(combine, |_| {})
    }

    /// Define a facet. Scalar inputs and outputs compare by value. Other values compare by allocation identity.
    pub fn define<'a>(
        combine: impl Fn(&[&I]) -> O + Send + Sync + 'static,
        configure: impl FnOnce(&mut FacetOptions<'a, I, O>),
    ) -> Self {
        Self::build(combine, configure, false)
    }

    fn build<'a>(
        combine: impl Fn(&[&I]) -> O + Send + Sync + 'static,
        configure: impl FnOnce(&mut FacetOptions<'a, I, O>),
        compare_inputs: bool,
    ) -> Self {
        let mut options = FacetOptions {
            static_only: false,
            input: None,
            output: None,
            enable: None,
        };
        configure(&mut options);
        Self::from_combiner(
            Arc::new(combine(&[])),
            Box::new(move |inputs| {
                let values = inputs
                    .iter()
                    .map(|input| {
                        input
                            .downcast_ref::<I>()
                            .ok_or(ConfigurationError::InvalidValueType)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Arc::new(combine(&values)))
            }),
            options,
            compare_inputs,
        )
    }

    fn from_combiner(
        default: Arc<O>,
        combine: Box<Combine>,
        options: FacetOptions<'_, I, O>,
        compare_inputs: bool,
    ) -> Self {
        let reader = FacetReader {
            key: next_key(),
            default,
        };
        Self {
            definition: Arc::new(Definition {
                key: reader.key,
                static_only: options.static_only,
                default: reader.default.clone(),
                combine,
                compare_input: options.input.map(erase_compare),
                compare_output: options.output.map(erase_compare),
                compare_inputs,
                enables: options.enable.map(|enable| enable(reader.clone())),
            }),
            reader,
            marker: PhantomData,
        }
    }

    /// Contribute a static value in extension precedence order.
    pub fn of(&self, input: I) -> Extension {
        Extension::facet(self.static_input(input))
    }

    pub(super) fn static_input(&self, input: I) -> Arc<Provider> {
        self.provider(Source::Static(Arc::new(vec![Arc::new(input) as Value])))
    }

    /// Compute one input when a declared dependency changes. An empty list
    /// caches the computed value until this provider is removed.
    ///
    /// # Panics
    /// Panics if this facet is [static-only](FacetOptions::static_only).
    pub fn compute(
        &self,
        declare: impl FnOnce(&mut FacetDependencies),
        compute: impl Fn(&StateContext<'_>) -> Result<I, ConfigurationError> + Send + Sync + 'static,
    ) -> Extension {
        self.compute_many(declare, move |state| Ok(vec![compute(state)?]))
    }

    /// Compute zero or more inputs at this provider's position in the facet.
    ///
    /// # Panics
    /// Panics if this facet is [static-only](FacetOptions::static_only).
    pub fn compute_many(
        &self,
        declare: impl FnOnce(&mut FacetDependencies),
        compute: impl Fn(&StateContext<'_>) -> Result<Vec<I>, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Extension {
        self.compute_candidate_many(declare, move |result| result.with_view(&compute))
    }

    /// Compute inputs from checked or Number result geometry. Like `compute_many`,
    /// this provider runs only when its declared dependencies change.
    pub fn compute_candidate_many(
        &self,
        declare: impl FnOnce(&mut FacetDependencies),
        compute: impl Fn(
            &StateContext<'_, CandidateSelection<'_>>,
        ) -> Result<Vec<I>, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Extension {
        self.compute_resolved(declare, move |s| s.with_candidate(&compute))
    }

    /// Compute inputs in Number coordinates. Field and facet reads use the same resolver
    /// and dependency cache as checked providers.
    pub fn compute_numeric_many(
        &self,
        declare: impl FnOnce(&mut FacetDependencies),
        compute: impl Fn(&super::numeric::StateContext<'_>) -> Result<Vec<I>, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Extension {
        self.compute_resolved(declare, move |s| s.with_number(&compute))
    }

    fn compute_resolved(
        &self,
        declare: impl FnOnce(&mut FacetDependencies),
        compute: impl Fn(&super::fields::ReadContext<'_>) -> Result<Vec<I>, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Extension {
        assert!(!self.definition.static_only, "Can't compute a static facet");
        let mut deps = FacetDependencies::default();
        declare(&mut deps);
        Extension::facet(self.provider(Source::Dynamic {
            deps,
            compute: Box::new(move |state| {
                Ok(compute(state)?
                    .into_iter()
                    .map(|value| Arc::new(value) as Value)
                    .collect())
            }),
        }))
    }

    /// Compute from one field. The field must be installed whenever this
    /// provider is active.
    ///
    /// # Panics
    /// Panics if this facet is [static-only](FacetOptions::static_only).
    pub fn from_field<T: Send + Sync + 'static>(
        &self,
        field: StateFieldReader<T>,
        input: impl Fn(&T) -> I + Send + Sync + 'static,
    ) -> Extension {
        self.compute_resolved(
            |deps| deps.field(&field),
            move |state| {
                let value = state.field_value(field.key)?;
                Ok(vec![input(
                    value
                        .downcast_ref()
                        .ok_or(ConfigurationError::InvalidValueType)?,
                )])
            },
        )
    }

    /// Use the field value itself as the facet input, without cloning its contents.
    /// The field must be installed. A static-only facet rejects this provider.
    pub fn from_field_value(&self, field: StateFieldReader<I>) -> Extension {
        assert!(!self.definition.static_only, "Can't compute a static facet");
        Extension::facet(self.provider(Source::Dynamic {
            deps: FacetDependencies(vec![Dependency::Field(field.key)]),
            compute: Box::new(move |s| Ok(vec![s.field_value(field.key)?])),
        }))
    }

    fn provider(&self, source: Source) -> Arc<Provider> {
        Arc::new(Provider {
            key: next_key(),
            definition: self.definition.clone(),
            source,
        })
    }
}

impl<T: Eq + Send + Sync + 'static> Facet<T, T> {
    fn first(default: T) -> Self {
        let default = Arc::new(default);
        let absent = default.clone();
        Self::from_combiner(
            default,
            Box::new(move |inputs| {
                if let Some(input) = inputs.first() {
                    let value = input
                        .downcast_ref::<T>()
                        .ok_or(ConfigurationError::InvalidValueType)?;
                    if value != absent.as_ref() {
                        return Ok(input.clone());
                    }
                }
                // Removing an explicit default must not invalidate its dependents.
                Ok(absent.clone())
            }),
            FacetOptions {
                static_only: false,
                input: Some(Box::new(PartialEq::eq)),
                output: Some(Box::new(PartialEq::eq)),
                enable: None,
            },
            false,
        )
    }
}

fn erase_compare<T: Send + Sync + 'static>(compare: Box<Compare<T>>) -> Box<Equal> {
    Box::new(move |a, b| {
        a.downcast_ref::<T>()
            .zip(b.downcast_ref::<T>())
            .is_some_and(|(a, b)| compare(a, b))
    })
}

pub(super) enum Source {
    Static(Arc<Vec<Value>>),
    Dynamic {
        deps: FacetDependencies,
        compute: Box<Compute>,
    },
}

pub(super) struct Definition {
    pub(super) key: Key,
    static_only: bool,
    pub(super) default: Value,
    pub(super) combine: Box<Combine>,
    pub(super) compare_input: Option<Box<Equal>>,
    pub(super) compare_output: Option<Box<Equal>>,
    pub(super) compare_inputs: bool,
    pub(super) enables: Option<Extension>,
}

pub(super) struct Provider {
    pub(super) key: Key,
    pub(super) definition: Arc<Definition>,
    pub(super) source: Source,
}

#[derive(Clone)]
pub(super) struct FacetGroup {
    pub(super) definition: Arc<Definition>,
    pub(super) providers: Vec<Arc<Provider>>,
}

impl FacetGroup {
    pub(super) fn is_static(&self) -> bool {
        self.providers
            .iter()
            .all(|provider| matches!(&provider.source, Source::Static(_)))
    }
}

impl fmt::Debug for FacetGroup {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FacetGroup")
            .field("key", &self.definition.key)
            .field(
                "providers",
                &self
                    .providers
                    .iter()
                    .map(|provider| provider.key)
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl PartialEq for FacetGroup {
    fn eq(&self, other: &Self) -> bool {
        self.definition.key == other.definition.key
            && self
                .providers
                .iter()
                .map(|provider| provider.key)
                .eq(other.providers.iter().map(|provider| provider.key))
    }
}

impl Eq for FacetGroup {}
