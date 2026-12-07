use std::ops::Range;

use super::{Chunk, Side, update::boundary};
use crate::{Assoc, ChangeDesc, MapMode, Text};

/// Context and size threshold for collapsing unchanged lines.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CollapseConfig {
    /// Number of context lines to keep next to each chunk.
    pub margin: usize,
    /// Minimum number of lines to hide, after subtracting context.
    /// Zero has the same effect as one.
    pub min_size: usize,
}

impl CollapseConfig {
    /// Height in CSS pixels used by the pin until the host measures a collapsed widget.
    pub const ESTIMATED_WIDGET_HEIGHT: f64 = 27.;
}

impl Default for CollapseConfig {
    fn default() -> Self {
        Self {
            margin: 3,
            min_size: 4,
        }
    }
}

/// One visual row in a fixed-height merge view.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectionRow {
    /// A visible line. `number` is one-based. `range` excludes the line ending.
    Line { number: usize, range: Range<usize> },
    /// A row that replaces the one-based, end-exclusive `lines` range.
    /// The byte range ends before the last hidden line's ending.
    Collapsed {
        lines: Range<usize>,
        range: Range<usize>,
    },
    /// A blank row. `at` is the byte position of the next row, or the document
    /// length if this spacer follows the last row.
    Spacer { at: usize },
}

/// Two row lists for a snapshot of a merge comparison.
///
/// This is the fixed-height counterpart of `@codemirror/merge` 6.13.0's
/// collapsed ranges and alignment spacers. It uses native [`Chunk`] boundaries
/// and UTF-8 byte offsets. Each line, collapsed range, and spacer takes one row.
/// It does not measure wrapping, widgets, or viewport heights.
#[derive(Clone, Debug)]
pub struct MergeProjection {
    a: Column,
    b: Column,
    gaps: Vec<Gap>,
}

impl MergeProjection {
    /// Project `a` and `b` using their current, ordered chunks. Use `None` to
    /// show all lines or `Some` to collapse unchanged ranges.
    ///
    /// # Panics
    ///
    /// Chunk offsets must be valid positions in the respective documents.
    pub fn new(a: &Text, b: &Text, chunks: &[Chunk], collapse: Option<CollapseConfig>) -> Self {
        let mut projection = Self::empty(a, b, chunks);
        projection.rebuild_collapse(collapse, true);
        projection
    }

    pub(super) fn reset_collapse(&mut self, collapse: Option<CollapseConfig>) {
        self.rebuild_collapse(collapse, false);
    }

    fn rebuild_collapse(&mut self, collapse: Option<CollapseConfig>, initial: bool) {
        self.a.collapsed.clear();
        self.b.collapsed.clear();
        if let Some(config) = collapse {
            for (i, gap) in self.gaps.iter().enumerate() {
                let first = i == 0;
                let last = i + 1 == self.gaps.len();
                // In the pin, installing chunks prunes ranges that touch
                // them. A collapse reset does not change the chunks.
                if initial && !first && config.margin == 0 {
                    continue;
                }
                self.a.collapse(&gap.a, first, last, config);
                self.b.collapse(&gap.b, first, last, config);
            }
        }
        self.rebuild_rows();
    }

    fn empty(a: &Text, b: &Text, chunks: &[Chunk]) -> Self {
        let mut gaps = Vec::with_capacity(chunks.len() + 1);
        let (mut pos_a, mut pos_b) = (0, 0);
        for i in 0..=chunks.len() {
            let chunk_a = chunks.get(i).map(|chunk| chunk.range(Side::A));
            let chunk_b = chunks.get(i).map(|chunk| chunk.range(Side::B));
            let end_a = chunk_a.as_ref().map(|range| range.start);
            let end_b = chunk_b.as_ref().map(|range| range.start);
            gaps.push(Gap {
                a: GapSide::new(a, pos_a, end_a),
                b: GapSide::new(b, pos_b, end_b),
                // Upstream syncs at the start of nonempty unchanged byte
                // ranges, not at a trailing empty line by itself.
                align: pos_a < end_a.unwrap_or(a.len()),
            });
            if let (Some(a), Some(b)) = (chunk_a, chunk_b) {
                (pos_a, pos_b) = (a.end, b.end);
            }
        }
        Self {
            a: Column::new(a),
            b: Column::new(b),
            gaps,
        }
    }

    /// View the rows on one side. Both sides have the same row count.
    pub fn rows(&self, side: Side) -> &[ProjectionRow] {
        &self.column(side).rows
    }

    /// The collapse ranges on one side, in UTF-8 bytes. The ranges do not
    /// block transactions or cursor positions. An edit can leave a partial
    /// line or map several ranges to overlapping spans. The fixed-height rows
    /// replace only complete lines and omit ranges fully covered by an earlier
    /// row. Such a range remains collapsed and can appear after expansion.
    /// If a mapped range touches a changed chunk, all ranges at its start
    /// are dropped.
    pub fn collapsed_ranges(&self, side: Side) -> &[Range<usize>] {
        &self.column(side).collapsed
    }

    /// Expand all ranges that start at `byte_start` on `side`. Also expand
    /// any ranges at the corresponding start on the other side and recompute
    /// alignment. A chunk starting exactly at `byte_start` does not contribute
    /// to the peer offset, even when that chunk is empty on `side`.
    /// Return false when no range starts at `byte_start`.
    pub fn expand(&mut self, side: Side, byte_start: usize) -> bool {
        if !self.column_mut(side).remove_collapse(byte_start) {
            return false;
        }
        let peer_start = self
            .gaps
            .iter()
            .map(|gap| match side {
                Side::A => (&gap.a, &gap.b),
                Side::B => (&gap.b, &gap.a),
            })
            .find(|(ours, _)| {
                ours.next_chunk_start
                    .is_none_or(|start| byte_start <= start)
            })
            .and_then(|(ours, peer)| peer.at.checked_add(byte_start.checked_sub(ours.at)?));
        if let Some(peer_start) = peer_start {
            self.column_mut(side.other()).remove_collapse(peer_start);
        }
        self.rebuild_rows();
        true
    }

    pub(super) fn update(
        &self,
        docs: (&Text, &Text),
        chunks: &[Chunk],
        edited: Side,
        mapped: &[Range<usize>],
        chunks_changed: bool,
    ) -> Self {
        let mut projection = Self::empty(docs.0, docs.1, chunks);
        for side in [Side::A, Side::B] {
            let column = projection.column_mut(side);
            let ranges = if side == edited {
                mapped
            } else {
                self.collapsed_ranges(side)
            };
            column.collapsed.extend_from_slice(ranges);
            if chunks_changed {
                prune_collapsed_ranges(&mut column.collapsed, chunks, side);
            }
        }
        projection.rebuild_rows();
        projection
    }

    fn column(&self, side: Side) -> &Column {
        match side {
            Side::A => &self.a,
            Side::B => &self.b,
        }
    }

    fn column_mut(&mut self, side: Side) -> &mut Column {
        match side {
            Side::A => &mut self.a,
            Side::B => &mut self.b,
        }
    }

    fn rebuild_rows(&mut self) {
        self.a.rows.clear();
        self.b.rows.clear();
        let (mut next_a, mut next_b) = (1, 1);
        for gap in &self.gaps {
            self.a.push_lines(next_a..gap.a.lines.start);
            self.b.push_lines(next_b..gap.b.lines.start);
            if gap.align {
                align(&mut self.a.rows, &mut self.b.rows, gap.a.at, gap.b.at);
            }
            self.a.push_lines(gap.a.lines.clone());
            self.b.push_lines(gap.b.lines.clone());
            (next_a, next_b) = (gap.a.lines.end, gap.b.lines.end);
        }
        align(
            &mut self.a.rows,
            &mut self.b.rows,
            self.a.doc.len(),
            self.b.doc.len(),
        );
    }
}

pub(super) fn build_collapsed_ranges(
    doc: &Text,
    chunks: &[Chunk],
    side: Side,
    config: CollapseConfig,
) -> Vec<Range<usize>> {
    build_collapsed_ranges_by(
        chunks.iter().map(|chunk| chunk.range(side)),
        config,
        |start, next| GapSide::new(doc, start, next).lines,
        |line| line_range(doc, line),
    )
}

pub(super) fn build_collapsed_ranges_by(
    chunks: impl Iterator<Item = Range<usize>>,
    config: CollapseConfig,
    gap_lines: impl Fn(usize, Option<usize>) -> Range<usize>,
    line_range: impl Fn(usize) -> Range<usize>,
) -> Vec<Range<usize>> {
    let mut start = 0;
    chunks
        .map(Some)
        .chain(std::iter::once(None))
        .enumerate()
        .filter_map(|(i, next)| {
            let lines = gap_lines(start, next.as_ref().map(|range| range.start));
            let last = next.is_none();
            if let Some(next) = next {
                start = next.end;
            }
            collapse_gap(lines, i == 0, last, config, &line_range)
        })
        .collect()
}

pub(super) fn map_collapsed_range(
    doc: &Text,
    range: &Range<usize>,
    changes: Option<&ChangeDesc>,
) -> Option<Range<usize>> {
    let Some(changes) = changes else {
        return Some(range.clone());
    };
    let mapped = map_collapsed_range_by(range, |at, assoc, mode| changes.map_pos(at, assoc, mode))?;
    (boundary(doc.as_str(), mapped.start) && boundary(doc.as_str(), mapped.end)).then_some(mapped)
}

pub(super) fn map_collapsed_range_by(
    range: &Range<usize>,
    map_pos: impl Fn(usize, Assoc, MapMode) -> Option<usize>,
) -> Option<Range<usize>> {
    // The pinned block replacement includes insertions at either edge.
    let mode = if range.is_empty() {
        MapMode::TrackBefore
    } else {
        MapMode::Simple
    };
    let start = map_pos(range.start, Assoc::Before, mode)?;
    let end = map_pos(range.end, Assoc::After, MapMode::Simple)?;
    Some(start..end)
}

pub(super) fn prune_collapsed_ranges(ranges: &mut Vec<Range<usize>>, chunks: &[Chunk], side: Side) {
    prune_collapsed_ranges_by(ranges, chunks, |chunk| chunk.range(side));
}

pub(super) fn prune_collapsed_ranges_by<T>(
    ranges: &mut Vec<Range<usize>>,
    chunks: &[T],
    chunk_range: impl Fn(&T) -> Range<usize>,
) {
    let touches_chunk = |range: &Range<usize>| {
        let i = chunks.partition_point(|chunk| chunk_range(chunk).end < range.start);
        chunks
            .get(i)
            .is_some_and(|chunk| chunk_range(chunk).start <= range.end)
    };
    // The pin prunes by start, not by range identity. Mapping keeps starts
    // ordered, but several ranges can map to the same start.
    let touched: Vec<_> = ranges
        .chunk_by(|a, b| a.start == b.start)
        .filter(|group| group.iter().any(touches_chunk))
        .map(|group| group[0].start)
        .collect();
    if !touched.is_empty() {
        ranges.retain(|range| touched.binary_search(&range.start).is_err());
    }
}

#[derive(Clone, Debug)]
struct Gap {
    a: GapSide,
    b: GapSide,
    align: bool,
}

#[derive(Clone, Debug)]
struct GapSide {
    at: usize,
    next_chunk_start: Option<usize>,
    lines: Range<usize>,
}

impl GapSide {
    fn new(doc: &Text, at: usize, next_chunk_start: Option<usize>) -> Self {
        // At EOF, emit the final line even if it has no ending.
        let line_at = |pos| doc.line_at(pos).expect("invalid merge chunk offset").number;
        let lines = line_at(at)..next_chunk_start.map_or_else(|| doc.line_count() + 1, line_at);
        Self {
            at,
            next_chunk_start,
            lines,
        }
    }

    fn collapse(
        &self,
        doc: &Text,
        first: bool,
        last: bool,
        config: CollapseConfig,
    ) -> Option<Range<usize>> {
        collapse_gap(self.lines.clone(), first, last, config, |line| {
            line_range(doc, line)
        })
    }
}

fn collapse_gap(
    lines: Range<usize>,
    first: bool,
    last: bool,
    config: CollapseConfig,
    line_range: impl Fn(usize) -> Range<usize>,
) -> Option<Range<usize>> {
    let from = lines
        .start
        .saturating_add(if first { 0 } else { config.margin });
    let to = lines
        .end
        .saturating_sub(if last { 0 } else { config.margin });
    (to.saturating_sub(from) >= config.min_size.max(1))
        .then(|| line_range(from).start..line_range(to - 1).end)
}

#[derive(Clone, Debug)]
struct Column {
    doc: Text,
    collapsed: Vec<Range<usize>>,
    rows: Vec<ProjectionRow>,
}

impl Column {
    fn new(doc: &Text) -> Self {
        Self {
            doc: doc.clone(),
            collapsed: Vec::new(),
            rows: Vec::new(),
        }
    }

    fn collapse(&mut self, gap: &GapSide, first: bool, last: bool, config: CollapseConfig) {
        // The reference looks up the last line even when the chunk ends
        // at virtual EOF. A reset with zero margin can therefore hide it.
        self.collapsed
            .extend(gap.collapse(&self.doc, first, last, config));
    }

    fn remove_collapse(&mut self, at: usize) -> bool {
        let start = self.collapsed.partition_point(|range| range.start < at);
        let count = self.collapsed[start..].partition_point(|range| range.start == at);
        self.collapsed.drain(start..start + count);
        count != 0
    }

    fn push_lines(&mut self, lines: Range<usize>) {
        if lines.is_empty() {
            return;
        }
        let bytes =
            line_range(&self.doc, lines.start).start..=line_range(&self.doc, lines.end - 1).end;
        let i = self
            .collapsed
            .partition_point(|range| range.start < *bytes.start());
        let mut next = lines.start;
        for range in self.collapsed[i..]
            .iter()
            .take_while(|range| bytes.contains(&range.start))
        {
            let start = self
                .doc
                .line_at(range.start)
                .expect("start of collapse range");
            let end = self.doc.line_at(range.end).expect("end of collapse range");
            // Keep partial ranges for the host, but do not hide a line that
            // the replacement covers only in part.
            if start.range.start != range.start || end.range.end != range.end {
                continue;
            }
            let (from, to) = (start.number, end.number + 1);
            if to <= next {
                continue;
            }
            self.rows.extend(visible_lines(&self.doc, next..from));
            self.rows.push(ProjectionRow::Collapsed {
                lines: from..to,
                range: range.clone(),
            });
            next = to;
        }
        self.rows.extend(visible_lines(&self.doc, next..lines.end));
    }
}

fn visible_lines(doc: &Text, lines: Range<usize>) -> impl Iterator<Item = ProjectionRow> + '_ {
    lines.map(|number| ProjectionRow::Line {
        number,
        range: line_range(doc, number),
    })
}

fn line_range(doc: &Text, number: usize) -> Range<usize> {
    doc.line(number).expect("line in merge projection").range
}

fn align(a: &mut Vec<ProjectionRow>, b: &mut Vec<ProjectionRow>, at_a: usize, at_b: usize) {
    if a.len() < b.len() {
        a.resize(b.len(), ProjectionRow::Spacer { at: at_a });
    } else if b.len() < a.len() {
        b.resize(a.len(), ProjectionRow::Spacer { at: at_b });
    }
}
