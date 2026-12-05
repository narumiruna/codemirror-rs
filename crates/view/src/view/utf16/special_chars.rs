//! Stock View 6.44.0 special-character replacements in UTF-16 units.
//! The host draws the widgets. See `docs/licenses/codemirror-view.txt`.

use std::{ops::Range, sync::LazyLock};

use codemirror_state::{
    Assoc,
    utf16::{EditorState, Extension, Facet, Line, Text, UnitRange, find_cluster_break},
};

pub use super::super::matches::{SpecialChar, SpecialCharWidget};
use super::{
    super::matches::{
        DEFAULT_CONTEXT,
        special_chars::{CONTROL_CHARACTER, stock_special_char},
    },
    EditorView, ViewException, ViewPlugin, ViewPluginType, ViewUpdate, Viewport,
    decorations::{Decoration, DecorationSet, ReplaceSpec},
};

static ENABLED: LazyLock<Facet<(), bool>> =
    LazyLock::new(|| Facet::new(|inputs| !inputs.is_empty()));
static TRACKER: LazyLock<ViewPluginType<(), Tracker>> = LazyLock::new(|| {
    ViewPluginType::define(|view, &()| Ok(Tracker::new(view.state, view.viewport)))
});
static STOCK: LazyLock<Extension> =
    LazyLock::new(|| Extension::group([ENABLED.of(()), TRACKER.of(())]));
const TAB: u16 = b'\t' as u16;

/// Install stock special-character highlighting. Installing it more than
/// once still produces one set. This does not register any input handlers.
pub fn highlight_special_chars() -> Extension {
    STOCK.clone()
}

/// Read the stock inline replacements for the current document and viewport.
/// Return an empty set when highlighting is not installed. This query scans
/// the current snapshot; it does not retain a browser plugin's previous set.
/// Scan visible ranges with up to 1000 extra units per edge on the same
/// stored line, unless a single visible range equals the viewport interval.
/// Do not round range endpoints to scalar boundaries. Lone surrogates,
/// supplementary characters, and stored breaks are not matches. CR and LF
/// inside a stored line are matches.
///
/// Set `replace_tabs` only if the host needs the stock tab fallback. Each tab
/// gives a width in default character columns. If the character width is in
/// scaled coordinates, divide the resulting width by the horizontal scale.
/// Tabs are rendered as spacing, not as control glyphs.
pub fn special_char_decorations(
    view: &EditorView,
    replace_tabs: bool,
) -> DecorationSet<SpecialCharWidget> {
    let state = view.state();
    if !*state
        .facet(&ENABLED)
        .expect("static special-character facet")
    {
        return DecorationSet::empty();
    }
    fresh(state, view.viewport(), replace_tabs)
}

type CharDecorations = DecorationSet<SpecialCharWidget>;

/// Read the retained stock projection for the view. Tab-size-only changes
/// keep existing widgets. Visible line edits update fallback widths in the
/// edited lines. Moving the visible ranges creates a fresh projection.
/// Widths are in character columns, not pixels. For a fresh snapshot query,
/// use [`special_char_decorations`].
pub fn special_char_decorations_for_view(
    view: &EditorView,
    replace_tabs: bool,
) -> Option<&DecorationSet<SpecialCharWidget>> {
    view.plugin(&TRACKER)
        .map(|tracker| &tracker.0[usize::from(replace_tabs)])
}

struct Tracker([CharDecorations; 2]);

impl Tracker {
    fn new(state: &EditorState, viewport: &Viewport) -> Self {
        Self([false, true].map(|tabs| fresh(state, viewport, tabs)))
    }
}

impl ViewPlugin for Tracker {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        let state = update.state();
        let viewport = update.viewport();
        let bounds = viewport.interval();
        let changed = update
            .changes()
            .desc()
            .changed_range_groups()
            .map(|(_, range)| range)
            .filter(|range| range.end >= bounds.start && range.start <= bounds.end)
            .reduce(|left, right| left.start..right.end);
        // Outside edits keep the old cache in the pin. A native set must
        // still be within the current document if the host reads it.
        let outside = changed.is_none()
            && update.doc_changed()
            && self
                .0
                .iter()
                .any(|set| set.iter(0).any(|range| range.to > state.text().len()));
        if update.viewport_moved()
            || outside
            || changed
                .as_ref()
                .is_some_and(|range| range.len() > DEFAULT_CONTEXT)
        {
            *self = Self::new(state, viewport);
        } else if let Some(changed) = changed {
            for (index, old) in self.0.iter_mut().enumerate() {
                *old = update_matches(old, update, &changed, index == 1)?;
            }
        }
        Ok(())
    }
}

fn update_matches(
    old: &CharDecorations,
    update: &ViewUpdate,
    changed: &Range<usize>,
    replace_tabs: bool,
) -> Result<CharDecorations, ViewException> {
    let state = update.state();
    let text = state.text();
    let mapped = old
        .map(update.changes())
        .map_err(|err| ViewException::new(format!("{err:?}")))?;
    let mut ranges = mapped.iter(0).cloned().collect::<Vec<_>>();
    for visible in update.viewport().visible_ranges() {
        let from = changed.start.max(visible.start);
        let to = changed.end.min(visible.end);
        if to < from {
            continue;
        }
        let first = text.line_at(from).expect("visible change start");
        let last = text.line_at(to).expect("visible change end");
        let start = if replace_tabs {
            first.range.start.max(visible.start)
        } else {
            from
        };
        let end = if replace_tabs {
            last.range.end.min(visible.end)
        } else {
            to
        };
        ranges.retain(|range| range.from < start || range.to > end);
        scan(
            state,
            std::iter::once(start..end),
            replace_tabs,
            &mut ranges,
        );
    }
    DecorationSet::new(text, ranges, true).map_err(|err| ViewException::new(err.to_string()))
}

fn fresh(state: &EditorState, viewport: &Viewport, replace_tabs: bool) -> CharDecorations {
    let text = state.text();
    let mut ranges = Vec::new();
    scan(
        state,
        match_ranges(text, viewport),
        replace_tabs,
        &mut ranges,
    );
    DecorationSet::new(text, ranges, false).expect("ordered unit replacements in the viewport")
}

fn scan(
    state: &EditorState,
    scans: impl IntoIterator<Item = Range<usize>>,
    replace_tabs: bool,
    ranges: &mut Vec<UnitRange<Decoration<SpecialCharWidget>>>,
) {
    let text = state.text();
    let tab_size = replace_tabs.then(|| state.tab_size().get());
    let mut tabs: Option<TabColumns> = None;
    for scan in scans {
        let mut pos = scan.start;
        let mut cursor = text
            .cursor_range(scan.start, scan.end)
            .expect("valid viewport");
        while let Some(fragment) = cursor.next() {
            if !cursor.line_break() {
                for (offset, unit) in fragment.iter_units(0..fragment.len()).unwrap().enumerate() {
                    let from = pos + offset;
                    let widget = if let Some(size) = tab_size.filter(|_| unit == TAB) {
                        if !tabs.as_ref().is_some_and(|tabs| tabs.line.contains(&from)) {
                            tabs = Some(TabColumns::new(text.line_at(from).unwrap()));
                        }
                        SpecialCharWidget::Tab {
                            columns: tabs.as_mut().unwrap().width_at(from, size),
                        }
                    } else if let Some(special) = stock_special_char(unit) {
                        SpecialCharWidget::Character(special)
                    } else {
                        continue;
                    };
                    ranges.push(UnitRange::new(
                        from,
                        from + 1,
                        Decoration::replace(Some(widget), ReplaceSpec::default()),
                    ));
                }
            }
            pos += fragment.len();
        }
    }
}

fn match_ranges(text: &Text, viewport: &Viewport) -> Vec<Range<usize>> {
    let visible = viewport.visible_ranges();
    if visible == std::slice::from_ref(&viewport.interval()) {
        return visible.to_vec();
    }
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for range in visible {
        let first = text.line_at(range.start).unwrap();
        let last = text.line_at(range.end).unwrap();
        let from = first
            .range
            .start
            .max(range.start.saturating_sub(DEFAULT_CONTEXT));
        let to = last
            .range
            .end
            .min(range.end.saturating_add(DEFAULT_CONTEXT));
        if let Some(previous) = ranges.last_mut().filter(|previous| previous.end >= from) {
            previous.end = to;
        } else {
            ranges.push(from..to);
        }
    }
    ranges
}

// For each tab, stock counts from the start of the full stored line, not
// the fragment. Retain the column modulo the tab size for successive tabs.
struct TabColumns {
    line: Range<usize>,
    units: Vec<u16>,
    pos: usize,
    column: usize,
}

impl TabColumns {
    fn new(line: Line) -> Self {
        Self {
            line: line.range,
            units: line.text.to_units(),
            pos: 0,
            column: 0,
        }
    }

    fn width_at(&mut self, from: usize, size: usize) -> usize {
        let to = from - self.line.start;
        while self.pos < to {
            if self.units[self.pos] == TAB {
                self.column = 0;
                self.pos += 1;
            } else {
                self.column = (self.column + 1) % size;
                // A cluster joined by ZWJ can already contain this tab or
                // another tab. Only tabs at a cluster start reset the column.
                self.pos = find_cluster_break(&self.units, self.pos, Assoc::After, true).unwrap();
            }
        }
        size - self.column
    }
}

/// The stock glyph and accessible label for a character widget.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpecialCharAppearance {
    pub glyph: char,
    /// Use for the tooltip and accessible name. Preserve all UTF-16 units.
    pub description: Vec<u16>,
}

/// Read the current translation of `Control character`, then append the
/// stock English name or hexadecimal code, as in View 6.44.0.
pub fn special_char_appearance(state: &EditorState, special: SpecialChar) -> SpecialCharAppearance {
    static KEY: LazyLock<Vec<u16>> = LazyLock::new(|| CONTROL_CHARACTER.encode_utf16().collect());
    let mut description = state.phrase(&KEY, &[]);
    description.push(u16::from(b' '));
    description.extend(special.description_suffix().encode_utf16());
    SpecialCharAppearance {
        glyph: special.placeholder(),
        description,
    }
}
