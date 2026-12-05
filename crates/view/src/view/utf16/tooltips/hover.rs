//! Accepted hover results and their shared host in UTF-16 states.

use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use codemirror_state::{
    Assoc, MapMode,
    utf16::{EditorState, Extension, Facet, StateEffect, StateEffectType, StateField, StateUpdate},
};

use crate::view::tooltips::{
    HoverSourceId, hover_host,
    hover_timing::{DEFAULT_DWELL, dwell},
    next_id,
};

use super::{SHOW_TOOLTIP, Tooltip};

mod session;

pub use session::{HoverPointer, HoverRequest, HoverSession};

/// Return true to close a locked hover on an accepted transaction.
pub type HoverUntil = Arc<dyn Fn(&StateUpdate<'_>) -> bool + Send + Sync>;
/// Return true to hide a section before mapping its old range.
pub type HoverHide = Arc<dyn Fn(&StateUpdate<'_>, &Tooltip) -> bool + Send + Sync>;

#[derive(Clone, Default)]
pub struct HoverOptions {
    /// Dismiss on edits or an explicit selection, even an unchanged selection.
    pub hide_on_change: bool,
    pub hide_on: Option<HoverHide>,
}

#[derive(Clone, Default)]
pub struct HoverActive {
    tooltips: Vec<Tooltip>,
    until: Option<HoverUntil>,
}

impl HoverActive {
    pub fn tooltips(&self) -> &[Tooltip] {
        &self.tooltips
    }

    pub fn is_locked(&self) -> bool {
        self.until.is_some() && !self.tooltips.is_empty()
    }
}

#[derive(Clone)]
struct Source {
    id: HoverSourceId,
    active: StateField<HoverActive>,
    set: StateEffectType<Option<HoverActive>>,
    dwell: Duration,
}

impl Source {
    fn active(&self, state: &EditorState) -> Option<Arc<HoverActive>> {
        state
            .context()
            .field(&self.active)
            .expect("valid hover state")
    }

    fn show(&self, tooltips: Vec<Tooltip>, until: Option<HoverUntil>) -> Option<StateEffect> {
        (!tooltips.is_empty()).then(|| self.set.of(Some(HoverActive { tooltips, until })))
    }

    fn close(&self) -> StateEffect {
        self.set.of(None)
    }
}

/// One hover source registration. Dispatch results directly with [`Self::show`],
/// or use a [`HoverSession`] to track timed and deferred source calls.
#[derive(Clone)]
pub struct HoverTooltip {
    source: Source,
    extension: Extension,
}

type Sources = Facet<Source, Vec<Source>>;
static SOURCES: LazyLock<Sources> = LazyLock::new(Facet::collect);

type Sections = Facet<Vec<Tooltip>, Vec<Tooltip>>;
pub(super) static SECTIONS: LazyLock<Sections> = LazyLock::new(|| {
    Facet::new(|inputs: &[&Vec<Tooltip>]| {
        inputs
            .iter()
            .flat_map(|list| list.iter())
            .cloned()
            .collect()
    })
});

static HOST: LazyLock<Extension> = LazyLock::new(|| {
    SHOW_TOOLTIP.compute(
        |deps| deps.facet(&SECTIONS.reader()),
        |state| Ok(hover_host(state.facet(&SECTIONS)?.as_ref())),
    )
});

static CLOSE_ALL: LazyLock<StateEffectType<()>> = LazyLock::new(StateEffectType::new);

/// Close all currently installed hover sources, not direct tooltips.
pub fn close_hover_tooltips() -> StateEffect {
    CLOSE_ALL.of(())
}

pub fn has_hover_tooltips(state: &EditorState) -> bool {
    !state
        .facet(&SECTIONS)
        .expect("valid hover sections")
        .is_empty()
}

/// Create a registration with a 300 ms dwell. Install its extension to collect
/// results into the shared hover host in extension precedence order.
pub fn hover_tooltip(options: HoverOptions) -> HoverTooltip {
    hover_tooltip_with_time(options, DEFAULT_DWELL)
}

/// Create a registration with a custom dwell. Zero uses the stock 300 ms.
pub fn hover_tooltip_with_time(options: HoverOptions, hover_time: Duration) -> HoverTooltip {
    let set = StateEffectType::<Option<HoverActive>>::new();
    let effect = set.clone();
    let active = StateField::new(
        |_| Ok(HoverActive::default()),
        move |previous: &HoverActive, update| {
            let mut active = previous.clone();
            let tr = update.transaction();
            let changes = update.changes();
            let changed = !changes.is_empty();
            if !active.tooltips.is_empty() {
                if (options.hide_on_change && (changed || tr.selection.is_some()))
                    || active.until.as_ref().is_some_and(|until| until(update))
                {
                    active.tooltips.clear();
                } else if let Some(hide) = &options.hide_on {
                    active.tooltips.retain(|tip| !hide(update, tip));
                }
            }
            if changed {
                active.tooltips.retain_mut(|tip| {
                    let Some(pos) = changes.map_pos(tip.pos, Assoc::Before, MapMode::TrackDel)
                    else {
                        return false;
                    };
                    tip.pos = pos;
                    tip.end = tip
                        .end
                        .and_then(|end| changes.map_pos(end, Assoc::Before, MapMode::Simple));
                    true
                });
            }
            for entry in &tr.effects {
                if let Some(next) = entry.get(&effect) {
                    active = next.clone().unwrap_or_default();
                    active.tooltips.retain(|tip| {
                        let end = tip.end.unwrap_or(tip.pos);
                        tip.pos <= end && end <= update.state().text().len()
                    });
                } else if entry.get(&CLOSE_ALL).is_some() {
                    active = HoverActive::default();
                }
            }
            if active.tooltips.is_empty() {
                active.until = None;
            }
            Ok(active)
        },
    );
    let source = Source {
        id: HoverSourceId(next_id()),
        active,
        set,
        dwell: dwell(hover_time),
    };
    let extension = Extension::group([
        (&source.active).into(),
        SECTIONS.from_field(source.active.reader(), |value| value.tooltips.clone()),
        HOST.clone(),
        SOURCES.of(source.clone()),
    ]);
    HoverTooltip { source, extension }
}

impl HoverTooltip {
    pub fn id(&self) -> HoverSourceId {
        self.source.id
    }

    pub fn extension(&self) -> Extension {
        self.extension.clone()
    }

    /// Read this source's accepted sections, or `None` when uninstalled.
    pub fn active(&self, state: &EditorState) -> Option<Arc<HoverActive>> {
        self.source.active(state)
    }

    /// Replace this source's sections in result document units. An empty
    /// reply has no effect. Invalid ranges are omitted at publication.
    /// Pass an `until` predicate to lock programmatic activation; the host
    /// can still close it explicitly. Later transactions run hide predicates
    /// before mapping the anchors.
    pub fn show(&self, tooltips: Vec<Tooltip>, until: Option<HoverUntil>) -> Option<StateEffect> {
        self.source.show(tooltips, until)
    }

    /// Dismiss this source only. Dispatch against a state with the extension.
    pub fn close(&self) -> StateEffect {
        self.source.close()
    }
}
