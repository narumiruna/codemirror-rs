//! A pane follows its own accepted chunk effects, not the pair's latest array.
use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use super::{ChunkArray, Chunks};
use crate::{
    ConfigurationError,
    merge::{CollapseConfig, utf16_collapse::CollapsedRanges},
    utf16::{EditorState, Extension, Precedence, StateEffectType, StateField, Text},
    view::utf16::{ViewException, ViewPlugin, ViewPluginType, ViewUpdate},
};

// The base paint plugin is installed before the filterable chunk initializer.
// Use the view plugin lifecycle: a missing field disables this instance and
// reports to this view's exception sink, not to the MergeView constructor.
struct PaintField;
impl PaintField {
    fn read(state: &EditorState) -> Result<Self, ViewException> {
        state
            .field(&FIELD)
            .map_err(|e| ViewException::new(format!("{e:?}")))?
            .map(|_| Self)
            .ok_or_else(|| ViewException::new("RangeError: missing merge chunk field"))
    }
}
impl ViewPlugin for PaintField {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        Self::read(update.state()).map(|_| ())
    }
}
pub(super) fn paint_field() -> Extension {
    static PLUGIN: LazyLock<ViewPluginType<(), PaintField>> =
        LazyLock::new(|| ViewPluginType::define(|ctx, _| PaintField::read(ctx.state)));
    PLUGIN.of(()).with_precedence(Precedence::Low)
}

pub(super) static SET: LazyLock<StateEffectType<ChunkArray>> = LazyLock::new(StateEffectType::new);
pub(super) static COLLAPSE: LazyLock<StateEffectType<Option<CollapseConfig>>> =
    LazyLock::new(StateEffectType::new);

#[derive(Clone)]
pub(super) struct Pane {
    pub field: Chunks,
    pub collapsed: CollapsedRanges,
}
impl Pane {
    fn ranges(field: &Chunks) -> impl Iterator<Item = Range<usize>> {
        field.chunks.iter().filter_map(|c| {
            let r = c.range(field.side);
            Some(usize::try_from(r.start.max(0)).ok()?..usize::try_from(r.end).ok()?)
        })
    }
    fn reset(
        &mut self,
        doc: &Text,
        config: Option<CollapseConfig>,
    ) -> Result<(), ConfigurationError> {
        self.collapsed = if let Some(config) = config {
            // Building a collapse looks up each chunk start in this document.
            if self
                .field
                .chunks
                .iter()
                .any(|c| !(0..=doc.len() as i64).contains(&c.range(self.field.side).start))
            {
                return Err(ConfigurationError::InvalidFieldData);
            }
            CollapsedRanges::from_ranges(doc, Self::ranges(&self.field), config)
        } else {
            CollapsedRanges::default()
        };
        Ok(())
    }
    pub fn new(
        field: Chunks,
        doc: &Text,
        config: Option<CollapseConfig>,
    ) -> Result<Self, ConfigurationError> {
        let mut p = Self {
            field,
            collapsed: CollapsedRanges::default(),
        };
        p.reset(doc, config)?;
        p.collapsed.prune_ranges(Self::ranges(&p.field));
        Ok(p)
    }
}
pub(super) static FIELD: LazyLock<StateField<Pane>> = LazyLock::new(|| {
    StateField::new(
        |_| Err(ConfigurationError::MissingField),
        |old: &Pane, update| {
            let mut p = old.clone();
            let tr = update.transaction();
            p.collapsed
                .map(&tr.changes)
                .map_err(|_| ConfigurationError::InvalidFieldData)?;
            for e in &tr.effects {
                if let Some(chunks) = e.get(&SET) {
                    p.field.chunks = chunks.clone();
                }
                if let Some(at) = e.get(super::uncollapse_unchanged()) {
                    p.collapsed.expand(*at);
                }
            }
            if let Some(config) = tr.effects.iter().rev().find_map(|e| e.get(&COLLAPSE)) {
                p.reset(update.state().text(), *config)?;
            }
            if !Arc::ptr_eq(&old.field.chunks, &p.field.chunks) {
                p.collapsed.prune_ranges(Pane::ranges(&p.field));
            }
            Ok(p)
        },
    )
});
