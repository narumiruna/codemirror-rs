//! Active line projections from `@codemirror/view` 6.44.0.
//! See `docs/licenses/codemirror-view.txt`.

use std::sync::LazyLock;

use codemirror_state::{
    EditError, RangeValue,
    utf16::{EditorState, Extension, Facet, RangeSet, UnitRange},
};

use super::decorations::{Decoration, DecorationSet, LineDecoration};
use crate::view::gutters::GutterMarker;

static ACTIVE_LINE: LazyLock<Facet<(), Vec<()>>> = LazyLock::new(Facet::collect);
static ACTIVE_GUTTER: LazyLock<Facet<(), Vec<()>>> = LazyLock::new(Facet::collect);

/// Enable stock active-line marks. The host supplies line block positions.
pub fn highlight_active_line() -> Extension {
    static EXTENSION: LazyLock<Extension> = LazyLock::new(|| ACTIVE_LINE.of(()));
    EXTENSION.clone()
}

/// Enable the stock active-line gutter class. This installs no gutter.
pub fn highlight_active_line_gutter() -> Extension {
    static EXTENSION: LazyLock<Extension> = LazyLock::new(|| ACTIVE_GUTTER.of(()));
    EXTENSION.clone()
}

/// Mark the visual block containing each selection head, including nonempty
/// selections. `block_start` supplies the host's current line block at that
/// UTF-16 position. Skip missing blocks and repeated block starts. Do not
/// substitute a logical line in place of missing layout.
///
/// The host calls this projection with fresh layout when needed. This does
/// not model the browser plugin's decoration cache or paint its marks.
pub fn active_line_decorations(
    state: &EditorState,
    block_start: impl FnMut(usize) -> Option<usize>,
) -> Result<DecorationSet, EditError> {
    if state.facet(&ACTIVE_LINE)?.is_empty() {
        return Ok(DecorationSet::empty());
    }
    static MARK: LazyLock<Decoration> =
        LazyLock::new(|| Decoration::line(LineDecoration::new("cm-activeLine")));
    let marks = project(state, block_start, |start| MARK.clone().range(start, start))?;
    DecorationSet::new(state.text(), marks, false).map_err(|_| EditError::InvalidRange)
}

/// Mark the stored logical line containing each selection head, irrespective
/// of visual blocks and viewport ranges. All positions count UTF-16 units.
pub fn active_line_gutter_markers(
    state: &EditorState,
) -> Result<RangeSet<GutterMarker>, EditError> {
    if state.facet(&ACTIVE_GUTTER)?.is_empty() {
        return Ok(RangeSet::empty());
    }
    let marker = GutterMarker::class("cm-activeLineGutter");
    let marks = project(
        state,
        |head| state.text().line_at(head).map(|line| line.range.start),
        |start| RangeValue::range(marker.clone(), start, start),
    )?;
    RangeSet::of(marks, false).map_err(|_| EditError::InvalidRange)
}

fn project<T>(
    state: &EditorState,
    mut start_for: impl FnMut(usize) -> Option<usize>,
    mut mark: impl FnMut(usize) -> UnitRange<T>,
) -> Result<Vec<UnitRange<T>>, EditError> {
    let mut last = None;
    let mut output = Vec::new();
    for range in state.selection().ranges() {
        let Some(start) = start_for(range.head()) else {
            continue;
        };
        if start > range.head() {
            return Err(EditError::InvalidRange);
        }
        if last.is_none_or(|previous| start > previous) {
            output.push(mark(start));
            last = Some(start);
        }
    }
    Ok(output)
}
