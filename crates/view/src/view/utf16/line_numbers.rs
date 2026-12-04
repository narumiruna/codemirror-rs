//! Stock line number projection from `@codemirror/view` 6.44.0.
//! See `docs/licenses/codemirror-view.txt` for the upstream MIT notice.
//!
//! The host requests stored logical lines and draws the result. The view
//! can retain spacer text without storing visual blocks or viewport geometry.

use std::{
    ops::RangeInclusive,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    ConfigurationError, EditError, MapMode, RangeValue,
    utf16::{EditorState, Extension, Facet, RangeSet},
};

use super::{
    EditorView, ViewException, ViewPlugin, ViewPluginType, ViewUpdate,
    active_lines::active_line_gutter_markers,
};

/// Format a one-based line number or the spacer sample number with the
/// current lossless state. The result can contain any UTF-16 units.
pub type LineNumberFormatter = Arc<dyn Fn(usize, &EditorState) -> Vec<u16> + Send + Sync>;

#[derive(Clone, Default)]
pub struct LineNumberConfig {
    /// If omitted, use decimal text.
    pub format_number: Option<LineNumberFormatter>,
}

/// A line number marker with a class and optional plain text. `Some(vec![])`
/// supplies content, so it suppresses the stock number without adding text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LineNumberMarker {
    pub element_class: String,
    pub content: Option<Vec<u16>>,
}

impl RangeValue for LineNumberMarker {
    fn eq(&self, other: &Self) -> bool {
        self == other
    }

    fn start_side(&self) -> i32 {
        -1
    }

    fn end_side(&self) -> i32 {
        -1
    }

    fn map_mode(&self) -> MapMode {
        MapMode::TrackBefore
    }

    fn is_point(&self) -> bool {
        true
    }
}

type MarkerSet = Arc<RangeSet<LineNumberMarker>>;

/// Markers for this column in the current document. Use UTF-16 offsets.
/// A marker contributes only at a requested line start. Markers follow the
/// range set cursor order. One or more content markers replace the number.
pub static LINE_NUMBER_MARKERS: LazyLock<Facet<MarkerSet, Vec<MarkerSet>>> =
    LazyLock::new(Facet::collect);

static CONFIG: LazyLock<Facet<LineNumberConfig, Vec<LineNumberConfig>>> =
    LazyLock::new(Facet::collect);
static COLUMN: LazyLock<Facet<LineNumberConfig, Option<LineNumberConfig>>> =
    LazyLock::new(|| Facet::new(|inputs: &[&LineNumberConfig]| inputs.first().copied().cloned()));
static RESOLVE_COLUMN: LazyLock<Extension> = LazyLock::new(|| {
    COLUMN.compute(
        |deps| deps.facet(&CONFIG.reader()),
        |state| {
            let configs = state.facet(&CONFIG)?;
            let mut formats = configs
                .iter()
                .filter_map(|config| config.format_number.as_ref());
            let first = formats.next();
            if let Some(first) = first
                && formats.any(|other| !Arc::ptr_eq(first, other))
            {
                return Err(ConfigurationError::InvalidFieldData);
            }
            Ok(LineNumberConfig {
                format_number: first.cloned(),
            })
        },
    )
});

/// Enable one before-side line number column. Multiple calls share the
/// column. Ignore omitted formatters. All supplied formatters must be the
/// same `Arc`; different formatters conflict even at different precedences.
pub fn line_numbers(config: LineNumberConfig) -> Extension {
    Extension::group([
        CONFIG.of(config),
        RESOLVE_COLUMN.clone(),
        TRACK_SPACER.clone(),
    ])
}

static SPACER: LazyLock<ViewPluginType<(), Spacer>> =
    LazyLock::new(|| ViewPluginType::define(|context, &()| Ok(Spacer(spacer_text(context.state)))));
static TRACK_SPACER: LazyLock<Extension> = LazyLock::new(|| SPACER.of(()));

struct Spacer(Vec<u16>);

impl ViewPlugin for Spacer {
    fn update(&mut self, update: &ViewUpdate) -> Result<(), ViewException> {
        let next = spacer_text(update.state());
        if self.0 != next {
            self.0 = next;
        }
        Ok(())
    }
}

fn spacer_text(state: &EditorState) -> Vec<u16> {
    state
        .facet(&COLUMN)
        .expect("valid line number config")
        .as_ref()
        .as_ref()
        .map_or_else(Vec::new, |config| {
            format_number(state, config, sample(state.text().line_count()))
        })
}

fn format_number(state: &EditorState, config: &LineNumberConfig, number: usize) -> Vec<u16> {
    config.format_number.as_ref().map_or_else(
        || number.to_string().encode_utf16().collect(),
        |format| format(number, state),
    )
}

fn sample(count: usize) -> usize {
    let mut sample = 9usize;
    while sample < count {
        sample = sample.saturating_mul(10).saturating_add(9);
    }
    sample
}

/// Borrow the current line number spacer text. The view formats it at
/// creation and after accepted updates, not when the host reads it. This is
/// sample text, not a measured width.
pub fn line_number_spacer(view: &EditorView) -> Option<&[u16]> {
    view.plugin(&SPACER).map(|value| value.0.as_slice())
}

/// Stock line number rows and a plain-text spacer sample, not a measured width.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineNumberProjection {
    pub spacer: Vec<u16>,
    pub rows: Vec<LineNumberRow>,
}

impl LineNumberProjection {
    /// The stock column class.
    pub const CLASS: &str = "cm-lineNumbers";
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineNumberRow {
    pub line_number: usize,
    /// Start of the stored line in UTF-16 units.
    pub from: usize,
    /// The stock label, if present, followed by local and active-line markers.
    pub markers: Vec<LineNumberMarker>,
}

/// Project the one-based, inclusive range of stored logical lines. Embedded
/// CR and LF units are content, not extra lines. Return `Ok(None)` if the
/// column is disabled, or [`EditError::InvalidRange`] for a nonempty request
/// outside the installed column's document.
///
/// An empty range requests only the spacer. Each query formats the smallest
/// all-nines number at least as large as the document's line count, then
/// formats the requested rows that have no content override. The projection
/// includes the stock active-line gutter class when that extension is installed.
pub fn line_number_projection(
    state: &EditorState,
    lines: RangeInclusive<usize>,
) -> Result<Option<LineNumberProjection>, EditError> {
    project(state, lines, None)
}

/// Project the current view's rows with its cached spacer. Only the requested
/// row labels invoke the formatter. Line positions are stored logical lines.
pub fn line_number_projection_for_view(
    view: &EditorView,
    lines: RangeInclusive<usize>,
) -> Result<Option<LineNumberProjection>, EditError> {
    project(view.state(), lines, line_number_spacer(view))
}

fn project(
    state: &EditorState,
    lines: RangeInclusive<usize>,
    spacer: Option<&[u16]>,
) -> Result<Option<LineNumberProjection>, EditError> {
    let column = state.facet(&COLUMN)?;
    let Some(config) = column.as_ref() else {
        return Ok(None);
    };
    let text = state.text();
    let count = text.line_count();
    if !lines.is_empty() && (*lines.start() == 0 || *lines.end() > count) {
        return Err(EditError::InvalidRange);
    }

    let format = |number| format_number(state, config, number);
    let mut projection = LineNumberProjection {
        spacer: spacer.map_or_else(|| format(sample(count)), <[u16]>::to_vec),
        rows: Vec::new(),
    };
    let mut lines = lines
        .map(|number| text.line(number).expect("validated line number"))
        .peekable();
    let Some(first) = lines.peek() else {
        return Ok(Some(projection));
    };

    let sets = state.facet(&LINE_NUMBER_MARKERS)?;
    let sets: Vec<_> = sets.iter().map(Arc::as_ref).collect();
    let mut local = RangeSet::iter_sets(&sets, first.range.start).peekable();
    let active = active_line_gutter_markers(state)?;
    let mut active = active.iter(first.range.start).peekable();
    for line in lines {
        let from = line.range.start;
        let mut markers = Vec::new();
        while let Some((_, range)) = local.next_if(|(_, range)| range.from <= from) {
            if range.from == from {
                markers.push(range.value.clone());
            }
        }
        if !markers.iter().any(|marker| marker.content.is_some()) {
            markers.insert(
                0,
                LineNumberMarker {
                    element_class: String::new(),
                    content: Some(format(line.number)),
                },
            );
        }
        while let Some(range) = active.next_if(|range| range.from <= from) {
            if range.from == from {
                markers.push(LineNumberMarker {
                    element_class: range.value.element_class.clone(),
                    content: None,
                });
            }
        }
        projection.rows.push(LineNumberRow {
            line_number: line.number,
            from,
            markers,
        });
    }
    Ok(Some(projection))
}
