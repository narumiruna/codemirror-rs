//! Number-coordinate callbacks use the same configuration and slot resolver as unit callbacks.
use super::{ChangeSet, EditorSelection, Error, StateSnapshot, Text};
use crate::{
    Annotation, ConfigurationError, StateFieldReader,
    field_value::from_value,
    utf16::{
        self as unit,
        configuration::Configuration,
        fields::{Evaluation, FieldValues, Geometry, Values},
    },
};
use std::{ops::Deref, sync::Arc};

/// State geometry and the slots available at this stage of evaluation.
#[derive(Copy, Clone)]
pub struct StateContext<'a> {
    pub(in crate::utf16) snapshot: &'a StateSnapshot,
    pub(in crate::utf16) values: &'a dyn Values,
    pub(in crate::utf16) config: &'a unit::StateConfig,
}
impl Deref for StateContext<'_> {
    type Target = StateSnapshot;
    fn deref(&self) -> &Self::Target {
        self.snapshot
    }
}
impl StateContext<'_> {
    pub fn config(&self) -> &unit::StateConfig {
        self.config
    }
    pub fn field<T: Send + Sync + 'static>(
        &self,
        field: &StateFieldReader<T>,
    ) -> Result<Option<Arc<T>>, ConfigurationError> {
        self.values.get(field.key)?.map(from_value).transpose()
    }
    pub fn facet<T: Send + Sync + 'static>(
        &self,
        facet: &unit::FacetReader<T>,
    ) -> Result<Arc<T>, ConfigurationError> {
        self.values
            .get(facet.key)?
            .map_or_else(|| Ok(facet.default.clone()), from_value)
    }
}

/// Field updates see the proposed selection and the policy-normalized result separately.
pub struct FieldUpdate<'a> {
    pub start: &'a StateContext<'a>,
    pub state: &'a StateContext<'a>,
    pub changes: &'a ChangeSet,
    pub new_selection: &'a EditorSelection,
    pub effects: &'a [unit::StateEffect],
    pub annotations: &'a [Annotation],
    pub scroll_into_view: bool,
}

pub use unit::FieldRegistration;

pub struct StateField<T>(unit::StateField<T>);
impl<T: Send + Sync + 'static> StateField<T> {
    pub fn new(
        create: impl Fn(&StateSnapshot) -> T + Send + Sync + 'static,
        update: impl Fn(&T, &FieldUpdate<'_>) -> T + Send + Sync + 'static,
    ) -> Self {
        Self::define(
            move |s| Ok(create(s)),
            move |old, tr| Ok(update(old, tr)),
            Default::default(),
        )
    }
    pub fn define(
        create: impl Fn(&StateContext<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
        update: impl Fn(&T, &FieldUpdate<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
        options: unit::StateFieldOptions<T>,
    ) -> Self {
        Self::define_shared(
            move |s| create(s).map(Arc::new),
            move |old, tr| update(old, tr).map(Arc::new),
            options.for_owned_values(),
        )
    }
    /// Return the same allocation when an object-valued field has not changed.
    pub fn define_shared(
        create: impl Fn(&StateContext<'_>) -> Result<Arc<T>, ConfigurationError> + Send + Sync + 'static,
        update: impl Fn(&Arc<T>, &FieldUpdate<'_>) -> Result<Arc<T>, ConfigurationError>
        + Send
        + Sync
        + 'static,
        options: unit::StateFieldOptions<T>,
    ) -> Self {
        Self(unit::StateField::define_resolved(
            move |s| s.with_number(&create),
            move |old, tr| tr.with_number(|tr| update(old, tr)),
            options,
        ))
    }
    /// Supply a configuration-specific initializer that can read other slots.
    pub fn init(
        &self,
        create: impl Fn(&StateContext<'_>) -> Result<T, ConfigurationError> + Send + Sync + 'static,
    ) -> FieldRegistration {
        self.0.init_resolved(move |s| s.with_number(&create))
    }
    pub fn checked_field(&self) -> &unit::StateField<T> {
        &self.0
    }
    pub fn reader(&self) -> StateFieldReader<T> {
        self.0.reader()
    }
}
impl<T> From<&StateField<T>> for FieldRegistration {
    fn from(field: &StateField<T>) -> Self {
        (&field.0).into()
    }
}
impl<T> From<&StateField<T>> for unit::Extension {
    fn from(field: &StateField<T>) -> Self {
        (&field.0).into()
    }
}

/// Changes, optional explicit selection and metadata of one resolved Number transaction.
#[derive(Clone, Debug)]
pub struct TransactionPlan {
    pub changes: ChangeSet,
    pub selection: Option<EditorSelection>,
    pub effects: Vec<unit::StateEffect>,
    pub annotations: Vec<Annotation>,
    pub scroll_into_view: bool,
}
impl TransactionPlan {
    pub fn new(changes: ChangeSet) -> Self {
        Self {
            changes,
            selection: None,
            effects: vec![],
            annotations: vec![],
            scroll_into_view: false,
        }
    }
}

/// Identity of a Number snapshot. This does not retain document or extension data.
#[derive(Clone, Debug)]
pub struct SnapshotIdentity(Arc<()>);
impl SnapshotIdentity {
    pub fn matches(&self, state: &EditorState) -> bool {
        Arc::ptr_eq(&self.0, &state.identity.0)
    }
}

#[derive(Clone, Debug)]
pub struct EditorState {
    identity: SnapshotIdentity,
    snapshot: StateSnapshot,
    fields: FieldValues,
    pub(in crate::utf16) configuration: Configuration,
    checked: std::sync::OnceLock<Result<unit::EditorState, crate::EditError>>,
}
impl EditorState {
    /// Install geometry-only fields on a snapshot. Use `with_extensions` for fallible definitions.
    pub fn new(
        snapshot: StateSnapshot,
        fields: impl IntoIterator<Item = FieldRegistration>,
    ) -> Self {
        let config = fields
            .into_iter()
            .fold(snapshot.config(), |c, f| c.with_field(f));
        let configuration =
            Configuration::from_settings(config).expect("valid field registrations");
        Self::create(snapshot, configuration).expect("infallible geometry fields")
    }
    pub fn with_extensions(
        doc: Text,
        selection: EditorSelection,
        root: unit::Extension,
    ) -> Result<Self, Error> {
        let configuration = Configuration::from_extension(root)?;
        let c = &configuration.settings;
        let snapshot = StateSnapshot::new(
            doc,
            selection,
            c.line_separator(),
            c.allow_multiple_selections(),
        )?;
        Self::create(snapshot, configuration)
    }
    pub(in crate::utf16) fn create(
        snapshot: StateSnapshot,
        configuration: Configuration,
    ) -> Result<Self, Error> {
        let fields = FieldValues::resolve_geometry(
            &configuration.settings,
            Geometry::Number(&snapshot),
            Evaluation::Create,
        )?;
        Ok(Self::from_resolved(snapshot, configuration, fields))
    }
    pub(in crate::utf16) fn from_resolved(
        snapshot: StateSnapshot,
        configuration: Configuration,
        fields: FieldValues,
    ) -> Self {
        Self {
            identity: SnapshotIdentity(Arc::new(())),
            snapshot,
            configuration,
            fields,
            checked: Default::default(),
        }
    }
    /// Project all installed slots without reinitialization. Reject an unrepresentable
    /// document, selection or range; never substitute an integer caret.
    pub fn to_checked(&self) -> Result<&unit::EditorState, crate::EditError> {
        self.checked
            .get_or_init(|| {
                let text = self.snapshot.text().to_checked()?;
                let selection = self.snapshot.selection().to_checked()?;
                selection.check(text.len())?;
                Ok(unit::EditorState(Arc::new(unit::Snapshot {
                    text: Arc::new(text),
                    selection,
                    configuration: self.configuration.clone(),
                    fields: self.fields.clone(),
                })))
            })
            .as_ref()
            .map_err(|e| *e)
    }
    pub fn snapshot_identity(&self) -> SnapshotIdentity {
        self.identity.clone()
    }
    pub fn snapshot(&self) -> &StateSnapshot {
        &self.snapshot
    }
    pub fn context(&self) -> StateContext<'_> {
        StateContext {
            snapshot: &self.snapshot,
            values: &self.fields,
            config: &self.configuration.settings,
        }
    }
    pub fn field<T: Send + Sync + 'static>(&self, reader: &StateFieldReader<T>) -> Option<&T> {
        self.fields.field_ref(reader)
    }
    pub fn facet<T: Send + Sync + 'static>(
        &self,
        facet: &unit::FacetReader<T>,
    ) -> Result<Arc<T>, ConfigurationError> {
        self.context().facet(facet)
    }
    pub fn update(
        &self,
        changes: &ChangeSet,
        selection: Option<&EditorSelection>,
    ) -> Result<Self, Error> {
        let plan = TransactionPlan {
            selection: selection.cloned(),
            ..TransactionPlan::new(changes.clone())
        };
        self.prepare_transaction([(crate::TransactionCoordinates::Original, plan)], true)?
            .apply()
    }
    /// Apply a resolved plan. Reconfiguration initializes new slots on the starting
    /// geometry before the update. Selection normalization uses the starting policy.
    pub fn apply(&self, plan: &TransactionPlan) -> Result<Self, Error> {
        super::PreparedTransaction::new(self, plan.clone())?.apply()
    }
    pub(super) fn evaluate(&self, plan: &TransactionPlan, doc: Text) -> Result<Self, Error> {
        let (next, proposed) =
            self.snapshot
                .updated_document(doc, &plan.changes, plan.selection.as_ref())?;
        let replacement = self.configuration.next(&plan.effects)?;
        let configuration = replacement.as_ref().unwrap_or(&self.configuration);
        let config = &configuration.settings;
        let snapshot =
            StateSnapshot::from_parts(next.text().clone(), next.selection().clone(), config);
        let previous;
        let previous = if replacement.is_some() {
            let interim = StateSnapshot::from_parts(
                self.snapshot.text().clone(),
                self.snapshot.selection().clone(),
                config,
            );
            previous = FieldValues::resolve_geometry(
                config,
                Geometry::Number(&interim),
                Evaluation::Reconfigure(&self.configuration.settings, &self.fields),
            )?;
            &previous
        } else {
            &self.fields
        };
        let fields = FieldValues::resolve_geometry(
            config,
            Geometry::Number(&snapshot),
            Evaluation::NumberUpdate {
                start: self,
                previous,
                plan,
                proposed: &proposed,
            },
        )?;
        Ok(Self::from_resolved(snapshot, configuration.clone(), fields))
    }
}
impl From<&unit::EditorState> for EditorState {
    fn from(s: &unit::EditorState) -> Self {
        let result = Self::from_resolved(s.into(), s.0.configuration.clone(), s.0.fields.clone());
        let _ = result.checked.set(Ok(s.clone()));
        result
    }
}
