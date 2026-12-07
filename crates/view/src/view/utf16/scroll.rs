use std::sync::{Arc, LazyLock};

use codemirror_state::{
    Assoc, MapMode,
    utf16::{
        ChangeDesc, EditorSelection, EditorState, Extension, Facet, SelectionRange,
        StateEffectType, StateField, StateFieldOptions, Text,
    },
};

use crate::view::scroll::{capture_snapshot, restore_offset};
pub use crate::view::{
    CursorScrollMargin, ScrollBlock, ScrollOffset, ScrollSnapshotGeometry, ScrollStrategy,
};

/// A request to reveal a UTF-16 range. The host measures and scrolls it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollTarget<R = SelectionRange> {
    pub range: R,
    pub x: ScrollStrategy,
    pub y: ScrollStrategy,
    pub x_margin: f64,
    pub y_margin: f64,
}

impl<R> ScrollTarget<R> {
    pub fn new(range: R) -> Self {
        let margins = CursorScrollMargin::default();
        Self {
            range,
            x: ScrollStrategy::Nearest,
            y: ScrollStrategy::Nearest,
            x_margin: margins.x,
            y_margin: margins.y,
        }
    }
}

impl ScrollTarget {
    pub fn at(position: usize) -> Self {
        Self::new(SelectionRange::new(position, position))
    }

    /// Plan movement for the editor's own scroller from UTF-16 caret measurements.
    pub fn plan_reveal(
        self,
        text: &Text,
        scroller: crate::FixedScroller,
        coords_at: impl FnMut(usize, Assoc) -> Option<crate::ScrollRect>,
    ) -> Option<crate::ScrollDelta> {
        let r = self.clip(text.len()).range;
        // The shared planner only reads these endpoints; it does not index a byte document.
        crate::ScrollTarget {
            range: codemirror_state::EditorSelection::range(
                r.anchor(),
                r.head(),
                None,
                None,
                r.assoc(),
            ),
            x: self.x,
            y: self.y,
            x_margin: self.x_margin,
            y_margin: self.y_margin,
        }
        .plan_clipped_reveal(scroller, coords_at, Some)
    }

    pub(super) fn caret(state: &EditorState, margins: CursorScrollMargin) -> Self {
        let main = state.selection().main();
        let range = if main.is_empty() {
            main
        } else {
            let assoc = if main.head() > main.anchor() {
                Assoc::Before
            } else {
                Assoc::After
            };
            EditorSelection::cursor(main.head(), Some(assoc), None, None)
        };
        Self {
            x_margin: margins.x,
            y_margin: margins.y,
            ..Self::new(range)
        }
    }

    pub(super) fn clip(self, len: usize) -> Self {
        if self.range.to() <= len {
            self
        } else {
            Self {
                range: SelectionRange::new(len, len),
                ..self
            }
        }
    }

    pub(super) fn map(self, changes: &ChangeDesc) -> Option<Self> {
        if changes.is_empty() {
            return Some(self);
        }
        Some(Self {
            range: self.range.map(changes, Assoc::Before).ok()?,
            ..self
        })
    }
}

/// Reveal a range. Within a transaction, the last explicit reveal or restore
/// takes precedence over the transaction's automatic caret reveal.
pub static SCROLL_INTO_VIEW: LazyLock<StateEffectType<ScrollTarget>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|target: &ScrollTarget, changes| target.map(changes))
});

/// A scroll position relative to a UTF-16 document anchor. This stores no
/// layout. The host supplies block geometry and scrolls its own scroller.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollSnapshot {
    anchor: usize,
    line_offset: f64,
    x: f64,
}

impl ScrollSnapshot {
    /// Read the block at `offset.y + 12 - padding_top`. If it precedes the
    /// viewport, use the first viewport block unless its top is more than
    /// 200 units below `offset.y`. Invalid or missing geometry returns `None`.
    /// Block and viewport positions must be in `0..=text.len()` in UTF-16 units.
    pub fn capture(
        text: &Text,
        geometry: ScrollSnapshotGeometry,
        line_at_height: impl FnOnce(f64) -> Option<ScrollBlock>,
    ) -> Option<Self> {
        let (anchor, line_offset) =
            capture_snapshot(geometry, |pos| pos <= text.len(), line_at_height)?;
        Some(Self {
            anchor,
            line_offset,
            x: geometry.offset.x,
        })
    }

    /// The exact reference position in UTF-16 units, before optional clipping.
    pub fn anchor(self) -> usize {
        self.anchor
    }

    /// Map the anchor before an insertion at that position, without rounding
    /// a position inside a surrogate pair. An empty description preserves the
    /// snapshot even when the anchor is beyond its length.
    pub fn map(self, changes: &ChangeDesc) -> Option<Self> {
        if changes.is_empty() {
            return Some(self);
        }
        Some(Self {
            anchor: changes.map_pos(self.anchor, Assoc::Before, MapMode::Simple)?,
            ..self
        })
    }

    /// Clip to a shorter document's end. Every in-bounds unit position is valid.
    pub fn clip(self, text: &Text) -> Self {
        Self {
            anchor: self.anchor.min(text.len()),
            ..self
        }
    }

    /// Plan an absolute offset for the editor's own scroller. `line_top_at`
    /// reads the current block top at the clipped unit anchor, in the same
    /// coordinates as during capture. The host applies the offset and handles
    /// clamping and rounding. Missing or invalid geometry returns `None`.
    pub fn plan_restore(
        self,
        text: &Text,
        line_top_at: impl FnOnce(usize) -> Option<f64>,
    ) -> Option<ScrollOffset> {
        restore_offset(
            self.x,
            self.line_offset,
            line_top_at(self.clip(text).anchor)?,
        )
    }
}

/// Restore a captured scroll position after layout. The last explicit
/// request wins, whether it is a reveal or a restore. Use the snapshot with
/// the document it came from, or map it through edits first.
pub static SCROLL_SNAPSHOT: LazyLock<StateEffectType<ScrollSnapshot>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|snapshot: &ScrollSnapshot, changes| snapshot.map(changes))
});

/// The pending host scroll operation. A restore is not a range reveal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollRequest {
    Reveal(ScrollTarget),
    Restore(ScrollSnapshot),
}

impl ScrollRequest {
    pub(super) fn map(self, changes: &ChangeDesc) -> Option<Self> {
        match self {
            Self::Reveal(target) => target.map(changes).map(Self::Reveal),
            Self::Restore(snapshot) => snapshot.map(changes).map(Self::Restore),
        }
    }

    pub(super) fn clip(self, text: &Text) -> Self {
        match self {
            Self::Reveal(target) => Self::Reveal(target.clip(text.len())),
            Self::Restore(snapshot) => Self::Restore(snapshot.clip(text)),
        }
    }
}

/// The last input in extension precedence order sets automatic caret margins.
/// This does not change explicit reveal effects.
pub static CURSOR_SCROLL_MARGIN: LazyLock<Facet<CursorScrollMargin, CursorScrollMargin>> =
    LazyLock::new(|| {
        Facet::new(|inputs: &[&CursorScrollMargin]| {
            inputs
                .last()
                .map_or_else(CursorScrollMargin::default, |input| **input)
        })
    });

static SCROLL_PAST_END: LazyLock<StateField<()>> = LazyLock::new(|| {
    StateField::define_shared(
        |_| Ok(Arc::new(())),
        |old, _| Ok(old.clone()),
        StateFieldOptions::default(),
    )
});

/// Enable bottom padding so the last line can scroll to the top. The host
/// measures its own scroller and applies the padding from [`EndScrollPadding`].
pub fn scroll_past_end() -> Extension {
    Extension::from(&*SCROLL_PAST_END)
}

/// Retain the last usable bottom padding for one view. An installation
/// starts at 1,000 px and resets after removal, even between measurements.
/// Use a new value when replacing the view.
#[derive(Debug, Default)]
pub struct EndScrollPadding(crate::view::EndScrollPadding);

impl EndScrollPadding {
    /// Return the bottom padding in pixels, or `None` when disabled. Invalid
    /// geometry does not replace the most recent valid measurement.
    pub fn update(
        &mut self,
        state: &EditorState,
        viewport_height: f64,
        line_height: f64,
        top_padding: f64,
    ) -> Option<f64> {
        let installation = state.context().field(&SCROLL_PAST_END).ok()?;
        self.0
            .measure(installation, viewport_height, line_height, top_padding)
    }
}
