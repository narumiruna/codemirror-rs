//! Host measurement delivery and the paired spacer field. Neither depends
//! on the filterable chunk initializer in the individual panes.
use super::{Editor, MergeView, Side};
use crate::{
    ConfigurationError, EditError,
    merge::{MergePaneGeometry, MergeSpacer, Utf16Chunk, alignment::align_utf16},
    utf16::{ChangeDesc, EditorState, Extension, StateEffectType, StateField, TransactionSpec},
    view::utf16::{ViewException, ViewMeasurements, Viewport, block_height_change},
};
use std::sync::{Arc, LazyLock};

type Spacers = Arc<[MergeSpacer]>;
fn mapped(old: &Spacers, changes: &ChangeDesc) -> Spacers {
    if old.is_empty() || changes.is_empty() {
        return old.clone();
    }
    old.iter().filter_map(|s| s.map_utf16(changes)).collect()
}
static ADJUST: LazyLock<StateEffectType<Spacers>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|spacers, changes| Some(mapped(spacers, changes)))
});
static SPACERS: LazyLock<StateField<Spacers>> = LazyLock::new(|| {
    StateField::new(
        |_| Ok(Arc::default()),
        |old: &Spacers, update| {
            let tr = update.transaction();
            if let Some(next) = tr.effects.iter().find_map(|e| e.get(&ADJUST)) {
                if next
                    .iter()
                    .any(|s| s.position > update.state().text().len())
                {
                    return Err(ConfigurationError::InvalidFieldData);
                }
                return Ok(next.clone());
            }
            Ok(mapped(old, tr.changes.desc()))
        },
    )
});

pub(super) fn extension() -> Extension {
    Extension::group([
        Extension::from(&*SPACERS),
        block_height_change(|u| {
            let old = u
                .start_state()
                .field(&SPACERS)
                .expect("typed spacer field")
                .unwrap_or_default();
            if u.transactions().iter().any(|s| {
                s.transaction()
                    .effects
                    .iter()
                    .any(|e| e.get(&ADJUST).is_some())
            }) && u
                .state()
                .field(&SPACERS)
                .expect("typed spacer field")
                .is_some_and(|new| *new != mapped(&old, u.changes().desc()))
            {
                return true;
            }
            // Rebuilding the text line containing a block widget changes the
            // height map. Merely shifting that line with an earlier edit does not.
            u.doc_changed()
                && old
                    .iter()
                    .filter_map(|s| u.start_state().text().line_at(s.position))
                    .any(|line| {
                        u.changes()
                            .desc()
                            .changed_ranges()
                            .any(|(r, _)| r.start <= line.range.end && r.end >= line.range.start)
                    })
        }),
    ])
}

/// Invalid host input or an uncaught listener error in the measurement frame.
#[derive(Debug)]
pub enum MeasurementError {
    Layout(EditError),
    Listener(ViewException),
}

impl Editor {
    /// Deliver this pane's host measurement before measuring pair alignment.
    /// An unchanged sample does not notify. Listeners may dispatch synchronously.
    pub fn report_measured_layout(
        &self,
        state: &EditorState,
        viewport: Viewport,
        sample: ViewMeasurements,
    ) -> Result<(), MeasurementError> {
        let mut view =
            self.view.native.try_borrow_mut().map_err(|_| {
                MeasurementError::Layout(ConfigurationError::DependencyCycle.into())
            })?;
        if !view.state().same_snapshot(state) {
            return Err(MeasurementError::Layout(EditError::MismatchedSnapshot));
        }
        let update = view
            .set_measured_layout_deferred(viewport, sample)
            .map_err(MeasurementError::Layout)?;
        drop(view);
        if let Some(u) = update {
            u.notify_measurement().map_err(MeasurementError::Listener)?;
        }
        Ok(())
    }

    /// Read the spacers to draw, including mapped spacers and the zero-height EOF block.
    pub fn spacers(&self) -> Result<Arc<[MergeSpacer]>, ConfigurationError> {
        self.state()
            .field(&SPACERS)?
            .as_deref()
            .cloned()
            .ok_or(ConfigurationError::MissingField)
    }
}

impl MergeView {
    /// Align two measured panes in A/B order. The heights and block tops must
    /// include the spacers drawn for these exact snapshots. Dispatch changes
    /// as ordinary filterable transactions, not synthetic listener calls.
    pub fn align_measured(
        &self,
        states: [&EditorState; 2],
        document_tops: [f64; 2],
        content_heights: [f64; 2],
        line_top: impl FnMut(Side, usize) -> Option<f64>,
    ) -> Result<(), EditError> {
        let editors = [&self.a, &self.b];
        let check = |i: usize| {
            if editors[i].state().same_snapshot(states[i]) {
                Ok(())
            } else {
                Err(EditError::MismatchedSnapshot)
            }
        };
        check(0)?;
        check(1)?;
        let spacers = [self.a.spacers()?, self.b.spacers()?];
        let viewport_start = |editor: &Editor| {
            editor
                .view
                .native
                .try_borrow()
                .map(|v| v.viewport().interval().start)
                .map_err(|_| ConfigurationError::DependencyCycle)
        };
        let starts = [viewport_start(&self.a)?, viewport_start(&self.b)?];
        let panes = std::array::from_fn(|i| MergePaneGeometry {
            document_top: document_tops[i],
            content_height: content_heights[i],
            viewport_start: starts[i],
            spacers: &spacers[i],
        });
        let docs = states.map(EditorState::text);
        let chunks = self
            .pair
            .published
            .borrow()
            .descriptors
            .clone()
            .filter(|cs| Utf16Chunk::geometry_fits(cs, docs))
            .ok_or(ConfigurationError::InvalidFieldData)?;
        let plan = align_utf16(docs.map(|d| d.len()), &chunks, panes, line_top)
            .ok_or(EditError::InvalidRange)?;
        check(0)?;
        check(1)?;
        for (i, next) in plan.into_iter().enumerate() {
            if let Some(next) = next {
                check(i)?;
                editors[i].dispatch(&[TransactionSpec {
                    effects: &[ADJUST.of(next.into())],
                    ..Default::default()
                }])?;
            }
        }
        Ok(())
    }
}
