//! Host services and presentation effects for lossless UTF-16 transactions.

use std::sync::LazyLock;

use codemirror_state::{
    RangeValue,
    utf16::{Facet, RangeSet, StateEffectType},
};

pub mod active_lines;
mod appearance;
mod clipboard;
mod composition;
mod crosshair;
pub mod decorations;
pub mod display;
pub mod drop_cursor;
pub mod events;
mod focus;
mod input;
pub mod keymap;
pub mod line_numbers;
mod listeners;
pub mod numeric;
pub mod panels;
mod placeholder;
mod plugins;
mod rectangle;
mod scroll;
pub mod selection_layers;
pub mod special_chars;
pub mod tooltips;
mod updates;
mod viewport;
mod whitespace;

pub use super::{
    ScrollAnchorAdjustment, ScrollAnchorGeometry, ViewException, ViewMeasurements,
    input::CompositionPhase,
};
pub use appearance::{dark_appearance, dark_appearance_enabled};
pub use clipboard::{
    ClipboardCopy, ClipboardLinewiseMemory, clipboard_input_filter, clipboard_output_filter,
    clipboard_paste_handler, plan_clipboard_copy, plan_clipboard_paste,
};
pub use composition::{CompositionInput, plan_composition_input, plan_composition_start};
pub use focus::{focus_change_effect, focus_change_transaction};
pub use input::{InputChange, InputHandling, input_handler};
pub use listeners::{exception_sink, log_exception, update_listener};
pub use placeholder::{PlaceholderProjection, placeholder_extension, placeholder_projection};
pub use plugins::{PluginContext, ViewPlugin, ViewPluginType};
pub use scroll::{
    CURSOR_SCROLL_MARGIN, CursorScrollMargin, EndScrollPadding, SCROLL_INTO_VIEW, SCROLL_SNAPSHOT,
    ScrollBlock, ScrollOffset, ScrollRequest, ScrollSnapshot, ScrollSnapshotGeometry,
    ScrollStrategy, ScrollTarget, scroll_past_end,
};
pub use updates::{
    EditorView, PendingViewUpdate, TransactionStep, ViewUpdate, block_height_change,
};
pub use viewport::Viewport;
pub use whitespace::{
    WhitespaceDecorations, highlight_trailing_whitespace, highlight_whitespace,
    whitespace_decorations,
};

/// A host-provided atomic span in a lossless document. When mapped through
/// changes, insertions at either outer edge stay outside the span.
#[derive(Clone, Copy, Debug)]
pub struct AtomicRange;

impl RangeValue for AtomicRange {
    fn end_side(&self) -> i32 {
        -1
    }
}

/// Atomic span sets in extension precedence order. Directional deletion
/// planners expand endpoints inside these spans. Ordinary input recognizes
/// edits at a skipped span edge. Positions are UTF-16 units.
/// Supply sets for the current document, for example from a computed facet.
/// This does not install input handlers or change cursor movement.
pub static ATOMIC_RANGES: LazyLock<Facet<RangeSet<AtomicRange>, Vec<RangeSet<AtomicRange>>>> =
    LazyLock::new(Facet::collect);

/// Request a plain-text announcement after the host accepts a transaction.
/// The message preserves all UTF-16 units and does not map through edits.
/// The host presents it using its accessibility services.
pub static ANNOUNCE: LazyLock<StateEffectType<Vec<u16>>> = LazyLock::new(StateEffectType::new);
