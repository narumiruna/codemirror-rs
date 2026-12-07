//! Headless lint markers for a batch of lossless UTF-16 ranges.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Assoc, ConfigurationError, EditError, MapMode, RangeValue,
    utf16::{
        ChangeSet, EditorSelection, EditorState, Extension, RangeSet, RangeSetBuilder,
        StateContext, StateEffect, StateEffectType, StateField, StateFieldOptions, StateUpdate,
        Text, TransactionPlan,
    },
};

use crate::lint::{DiagnosticMessageRenderer, Severity, markers};

mod action;
mod config;
pub mod gutter;
pub mod hover;
pub mod panel;
pub mod providers;
pub mod workers;

pub use action::{Action, ActionButtonLabel, ActionHost};
pub use config::MarkerFilter;

/// A lint source payload. Offsets and the message count exact UTF-16 units.
/// Mapping a marker does not change this payload or its identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    /// Raw source offsets. A point immediately before the document has no
    /// sliceable range. Use `unit_range` before indexing a document.
    pub range: Range<i128>,
    pub severity: Severity,
    pub message: Vec<u16>,
    pub render_message: Option<DiagnosticMessageRenderer>,
    pub source: Option<Vec<u16>>,
    pub mark_class: Option<Vec<u16>>,
    pub actions: Vec<Action>,
}

impl Diagnostic {
    pub fn new(range: Range<usize>, severity: Severity, message: Vec<u16>) -> Self {
        Self::raw(range.start as i128..range.end as i128, severity, message)
    }

    /// Keep a signed host point without substituting a document offset.
    pub fn point(position: isize, severity: Severity, message: Vec<u16>) -> Self {
        Self::raw(position as i128..position as i128, severity, message)
    }

    fn raw(range: Range<i128>, severity: Severity, message: Vec<u16>) -> Self {
        Self {
            range,
            severity,
            message,
            render_message: None,
            source: None,
            mark_class: None,
            actions: Vec::new(),
        }
    }

    /// Return ordered, nonnegative endpoints. The caller must still check
    /// document bounds before slicing.
    pub fn unit_range(&self) -> Option<Range<usize>> {
        let from = usize::try_from(self.range.start).ok()?;
        let to = usize::try_from(self.range.end).ok()?;
        (from <= to).then_some(from..to)
    }
}

/// One marker segment shared by the diagnostic identities at that range.
pub type DiagnosticMarker = markers::DiagnosticMarker<Diagnostic>;

/// A projection of the current severity and stock or custom CSS classes.
/// Point widgets use stock classes only. Units preserve custom class text.
pub fn marker_class(marker: &DiagnosticMarker) -> Vec<u16> {
    let severity = marker
        .diagnostics()
        .iter()
        .map(|d| d.severity)
        .max()
        .unwrap_or(Severity::Hint);
    let level = match severity {
        Severity::Hint => "hint",
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Error => "error",
    };
    let role = if marker.is_point() {
        "cm-lintPoint"
    } else {
        "cm-lintRange"
    };
    let mut classes: Vec<u16> = format!("{role} {role}-{level}").encode_utf16().collect();
    if !marker.is_point() {
        for units in marker
            .diagnostics()
            .iter()
            .filter_map(|d| d.mark_class.as_deref())
            .filter(|class| !class.is_empty())
        {
            classes.push(u16::from(b' '));
            classes.extend_from_slice(units);
        }
    }
    classes
}

/// Install a marker list filter. Filters run in extension precedence order on
/// each publication and read the candidate result, including its configuration.
/// A filter can retain, reorder, drop, or add diagnostic identities.
/// Reconfiguring a filter alone does not recreate existing markers.
pub fn marker_filter(
    filter: impl Fn(
        Vec<Arc<Diagnostic>>,
        &StateContext<'_>,
    ) -> Result<Vec<Arc<Diagnostic>>, ConfigurationError>
    + Send
    + Sync
    + 'static,
) -> Extension {
    shared_marker_filter(Arc::new(filter))
}

/// Install an existing callback. Identical leading callbacks merge as one;
/// after two different callbacks compose, later occurrences run in order.
/// This does not deduplicate the source registrations or the effect payload.
pub fn shared_marker_filter(filter: Arc<MarkerFilter>) -> Extension {
    Extension::group([
        config::CONFIG.of(config::Input::MarkerFilter(filter)),
        extension(),
    ])
}

/// Replace the active batch. Use ranges in the result document's units.
/// An inactive field ignores this effect. Use [`set_diagnostics`] to install it.
pub static SET_DIAGNOSTICS_EFFECT: LazyLock<StateEffectType<Vec<Arc<Diagnostic>>>> =
    LazyLock::new(StateEffectType::new);

fn publication<'a>(
    effect: &'a StateEffect,
    update: &StateUpdate<'_>,
) -> Result<Option<&'a [Arc<Diagnostic>]>, ConfigurationError> {
    Ok(effect
        .get(&SET_DIAGNOSTICS_EFFECT)
        .map(Vec::as_slice)
        .or(workers::current_publication(effect, update)?))
}

#[derive(Clone)]
struct BatchState {
    markers: Arc<RangeSet<DiagnosticMarker>>,
    before_start: Option<DiagnosticMarker>,
    selected: Option<panel::PanelSelection>,
    panel_open: bool,
}

static BATCH: LazyLock<StateField<BatchState>> = LazyLock::new(|| {
    StateField::define_shared(
        |_| {
            Ok(Arc::new(BatchState {
                markers: Arc::new(RangeSet::empty()),
                before_start: None,
                selected: None,
                panel_open: false,
            }))
        },
        |old, update| {
            let changes = update.changes();
            let mut result = None;
            if !changes.is_empty() && (!old.markers.is_empty() || old.before_start.is_some()) {
                let mut before_start = old.before_start.clone();
                let mut markers = old
                    .markers
                    .map_desc(changes)
                    .map_err(|_| ConfigurationError::InvalidFieldData)?;
                // A negative-only chunk is outside the changed ranges. Its
                // base maps to zero when the first change starts at zero.
                if changes
                    .changed_ranges()
                    .next()
                    .is_some_and(|(r, _)| r.start == 0)
                    && let Some(point) = before_start.take()
                {
                    let mut visible = RangeSetBuilder::new();
                    visible.add(0, 0, point).expect("single point");
                    markers = visible.finish();
                }
                let selected = old.selected.as_ref().and_then(|selected| {
                    let after = changes.map_pos(selected.anchor, Assoc::After, MapMode::Simple)?;
                    panel::find(&markers, Some(&selected.diagnostic), after)
                        .or_else(|| panel::find(&markers, None, after))
                });
                let panel_open = old.panel_open
                    && (!markers.is_empty()
                        || before_start.is_some()
                        || !config::auto_panel(update.state())?);
                result = Some(BatchState {
                    markers: Arc::new(markers),
                    before_start,
                    selected,
                    panel_open,
                });
            }
            for effect in &update.transaction().effects {
                if let Some(diagnostics) = publication(effect, update)? {
                    let inputs = update.state().facet(&config::CONFIG)?;
                    let mut filters = crate::lint::providers::combine_callbacks(
                        inputs.iter().filter_map(|input| match input {
                            config::Input::MarkerFilter(filter) => Some(filter),
                            _ => None,
                        }),
                    );
                    let text = update.state().text();
                    let (markers, before_start) = if let Some(first) = filters.next() {
                        let filtered = filters.try_fold(
                            first(diagnostics.to_vec(), update.state())?,
                            |list, filter| filter(list, update.state()),
                        )?;
                        build(text, &filtered)?
                    } else {
                        build(text, diagnostics)?
                    };
                    let panel_open = if config::auto_panel(update.state())? {
                        !diagnostics.is_empty()
                    } else {
                        result.as_ref().unwrap_or(old).panel_open
                    };
                    let selected = panel::find(&markers, None, 0);
                    result = Some(BatchState {
                        markers: Arc::new(markers),
                        before_start,
                        selected,
                        panel_open,
                    });
                } else if let Some(open) = effect.get(&panel::TOGGLE_PANEL) {
                    result
                        .get_or_insert_with(|| old.as_ref().clone())
                        .panel_open = *open;
                } else if let Some(selected) = effect.get(&panel::SELECT_ROW) {
                    let end = update.state().text().len();
                    if selected.anchor <= end && selected.head <= end {
                        result.get_or_insert_with(|| old.as_ref().clone()).selected =
                            Some(selected.clone());
                    }
                }
            }
            Ok(result.map_or_else(|| old.clone(), Arc::new))
        },
        StateFieldOptions::default().provide(|field| {
            Extension::group([
                (&*workers::REVISION).into(),
                panel::provide(field),
                hover::lint_hover_tooltip().extension(),
                hover::navigation_hover_extension(),
            ])
        }),
    )
});

/// Install the batch marker field, Diagnostics panel, and body hover source.
/// This does not schedule lint scans or run hover lookups.
/// The separate [`super::PointDiagnostic`] API keeps its existing field.
pub fn extension() -> Extension {
    (&*BATCH).into()
}

/// Replace or clear the markers. Install the field on the first publication.
/// Endpoints can split surrogate pairs. Body markers ignore starts past EOF.
/// An installed gutter needs a valid line start lookup and rejects such starts.
/// An end past EOF clips to the document, with an inclusive end at the clip.
/// A `-1..-1` source point stays outside the document when published alone.
/// The body counts it but does not iterate it. The gutter rejects it unless
/// its filter removes it. Other negative or reversed ranges that remain
/// after filtering reject the transaction.
pub fn set_diagnostics(
    state: &EditorState,
    diagnostics: Vec<Arc<Diagnostic>>,
) -> Result<TransactionPlan, EditError> {
    let mut plan = plan(state)?;
    plan.effects.push(SET_DIAGNOSTICS_EFFECT.of(diagnostics));
    if state.field(&BATCH)?.is_none() {
        plan.effects.push(extension().append());
    }
    Ok(plan)
}

/// Read current marker segments. A zero-width point can represent a short
/// span of stored line breaks. Content CR and LF are not stored breaks.
pub fn diagnostic_markers(
    state: &EditorState,
) -> Result<Arc<RangeSet<DiagnosticMarker>>, EditError> {
    Ok(state.field(&BATCH)?.map_or_else(
        || Arc::new(RangeSet::empty()),
        |batch| batch.markers.clone(),
    ))
}

/// Count marker segments rather than source payloads. Overlap can combine
/// several diagnostics in one segment or split a diagnostic into several.
pub fn diagnostic_count(state: &EditorState) -> Result<usize, EditError> {
    Ok(state.field(&BATCH)?.map_or(0, |batch| {
        batch.markers.len() + usize::from(batch.before_start.is_some())
    }))
}

/// Visit diagnostic identities with their currently mapped ranges.
pub fn for_each_diagnostic(
    state: &EditorState,
    visit: impl FnMut(Range<usize>, Arc<Diagnostic>),
) -> Result<(), EditError> {
    if let Some(batch) = state.field(&BATCH)? {
        markers::for_each_mapped(batch.markers.iter(0), visit);
    }
    Ok(())
}

/// Select the next diagnostic in stored marker layer order and request reveal.
/// Wrap at EOF. A later point can set the head before the anchor.
/// For the keyboard hover, pass the proposed range to
/// [`hover::plan_navigation_hover`] after accepting the selection plan.
pub fn next_diagnostic(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    let Some(batch) = state.field(&BATCH)? else {
        return Ok(None);
    };
    let selection = state.selection().main();
    let selected = selection.from()..selection.to();
    let find = |after| panel::find(&batch.markers, None, after).map(|row| row.anchor..row.head);
    find(selected.end.saturating_add(1))
        .or_else(|| find(0).filter(|range| *range != selected))
        .map(|range| select(state, range))
        .transpose()
}

/// Select the previous marker segment and request reveal. Wrap at the start.
/// The host can show a hover after adopting the plan.
pub fn previous_diagnostic(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    let Some(batch) = state.field(&BATCH)? else {
        return Ok(None);
    };
    let selection = state.selection().main();
    let mut previous = None;
    let mut last = None;
    batch.markers.between(0, state.text().len(), |marker| {
        if marker.to < selection.to()
            && previous
                .as_ref()
                .is_none_or(|range: &Range<usize>| range.start < marker.from)
        {
            previous = Some(marker.from..marker.to);
        }
        if last
            .as_ref()
            .is_none_or(|range: &Range<usize>| range.start < marker.from)
        {
            last = Some(marker.from..marker.to);
        }
        true
    });
    previous
        .or_else(|| last.filter(|range| range.start != selection.from()))
        .map(|range| select(state, range))
        .transpose()
}

fn plan(state: &EditorState) -> Result<TransactionPlan, EditError> {
    Ok(TransactionPlan::new(ChangeSet::of(state.text().len(), [])?))
}

fn select(state: &EditorState, range: Range<usize>) -> Result<TransactionPlan, EditError> {
    let mut plan = plan(state)?;
    plan.selection = Some(EditorSelection::single(range.start, range.end));
    plan.scroll_into_view = true;
    Ok(plan)
}

fn build(
    text: &Text,
    diagnostics: &[Arc<Diagnostic>],
) -> Result<(RangeSet<DiagnosticMarker>, Option<DiagnosticMarker>), ConfigurationError> {
    if diagnostics
        .iter()
        .any(|d| d.unit_range().is_none() && d.range != (-1..-1))
    {
        return Err(ConfigurationError::InvalidFieldData);
    }
    let eof = text.len();
    let mut result = RangeSetBuilder::new();
    let negative: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.range.start == -1)
        .cloned()
        .collect();
    let mut before_start =
        (!negative.is_empty()).then(|| DiagnosticMarker::point_at_source(negative));
    markers::split_diagnostics(
        eof,
        diagnostics.iter().filter(|d| d.range.start >= 0),
        |d| d.range.start as usize..(d.range.end as usize).min(eof),
        |d| (d.range.end as usize > eof).then_some(d.range.end as usize),
        |range| {
            if range.len() >= 10 {
                return false;
            }
            let mut cursor = text
                .cursor_range(range.start, range.end)
                .expect("in-bounds marker");
            while cursor.next().is_some() {
                if !cursor.line_break() {
                    return false;
                }
            }
            true
        },
        |from, to, marker| {
            // RangeSetBuilder resets a negative chunk base at the first
            // nonnegative marker. Both entries start at that marker's base.
            if let Some(point) = before_start.take() {
                result.add(from, from, point).expect("leading point");
            }
            result
                .add(from, to, marker)
                .expect("ordered diagnostic marker");
        },
    );
    Ok((result.finish(), before_start))
}
