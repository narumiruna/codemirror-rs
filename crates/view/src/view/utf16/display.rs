//! Logical display blocks in UTF-16 units, before measurement and painting.
//! Based on the `@codemirror/view` 6.44.0 tile builder. See
//! `docs/licenses/codemirror-view.txt` for the upstream MIT notice.

use std::ops::Range;

use codemirror_state::{
    EditError, RangeValue, SpanIterator,
    utf16::{RangeSet, Text},
};

use super::decorations::{Decoration, DecorationKind, DecorationSet};

pub mod blocks;
pub mod geometry;
pub mod wrappers;

/// A line or block widget in display order. The range excludes any stored
/// line break immediately after this block (`break_after`).
#[derive(Debug)]
pub struct DisplayBlock<W> {
    pub range: Range<usize>,
    pub break_after: bool,
    pub kind: DisplayBlockKind<W>,
}

#[derive(Debug)]
pub enum DisplayBlockKind<W> {
    /// A logical display line, possibly split by a block widget or joined by
    /// an inline replacement. Text runs exclude stored line breaks.
    Line(Vec<DisplayRun<W>>),
    /// A block widget or replacement, including a replacement with no widget.
    Widget(Decoration<W>),
}

/// A text range or an inline widget in a display line. A widget range can
/// be empty, and its decoration may be a replacement with no widget value.
#[derive(Debug)]
pub enum DisplayRun<W> {
    Text(Range<usize>),
    Widget {
        range: Range<usize>,
        decoration: Decoration<W>,
    },
}

/// One inline mark fragment on a display line. Mark precedence determines
/// its parent, so crossing source ranges can split one mark into fragments.
#[derive(Debug)]
pub struct DisplayMark {
    pub block_index: usize,
    pub runs: Range<usize>,
    pub class: String,
    /// The parent fragment's index in [`DisplayPlan::marks`].
    pub parent: Option<usize>,
}

/// Display blocks with the classes contributed by line decorations.
#[derive(Debug)]
pub struct DisplayPlan<W> {
    blocks: Vec<DisplayBlock<W>>,
    line_classes: Vec<(usize, String)>,
    marks: Vec<DisplayMark>,
}

impl<W> DisplayPlan<W> {
    pub fn blocks(&self) -> &[DisplayBlock<W>] {
        &self.blocks
    }

    /// The added classes for a display block, in decoration order, joined
    /// with spaces. Returns an empty string for a block without line classes
    /// or an absent block. The host supplies any base line class.
    pub fn line_classes(&self, block_index: usize) -> &str {
        self.line_classes
            .binary_search_by_key(&block_index, |&(index, _)| index)
            .map_or("", |index| self.line_classes[index].1.as_str())
    }

    /// Inline mark fragments in opening order. This is empty unless the
    /// planner projects mark nesting.
    pub fn marks(&self) -> &[DisplayMark] {
        &self.marks
    }
}

/// Plan the whole document from direct decoration sets in precedence order.
/// Supply sets for the current text. Out-of-bounds sets return `InvalidRange`.
/// All ranges count UTF-16 units. Overlapping replacements can shorten or
/// omit later runs; each emitted widget retains its decoration instance.
///
/// This follows the pinned view's display tile order without marks, line
/// attributes, or block wrappers. It does not compute viewport gaps, wrapping,
/// geometry, cursor buffers, or paint.
pub fn plan_display<W: PartialEq>(
    text: &Text,
    sets: &[DecorationSet<W>],
) -> Result<Vec<DisplayBlock<W>>, EditError> {
    Ok(build_display(text, sets, DisplayParts::Geometry)?.blocks)
}

/// Like [`plan_display`], but also project classes onto the display lines
/// that receive them. A line decoration contributes only when traversal
/// reaches it and opens a display line there. A replacement can hide a line
/// decoration or join its position to a line that is already open.
///
/// This does not project inline marks or compute layout.
pub fn plan_display_with_line_classes<W: PartialEq>(
    text: &Text,
    sets: &[DecorationSet<W>],
) -> Result<DisplayPlan<W>, EditError> {
    build_display(text, sets, DisplayParts::LineClasses)
}

/// Like [`plan_display_with_line_classes`], but split runs and preserve the
/// nesting of typed class marks. Inline widgets can be inside a mark. A
/// stored break or block widget closes the current line's fragments.
///
/// This does not model DOM text chunks, cursor buffers, or rendering.
pub fn plan_display_with_mark_nesting<W: PartialEq>(
    text: &Text,
    sets: &[DecorationSet<W>],
) -> Result<DisplayPlan<W>, EditError> {
    build_display(text, sets, DisplayParts::MarkNesting)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DisplayParts {
    Geometry,
    LineClasses,
    MarkNesting,
}

fn build_display<W: PartialEq>(
    text: &Text,
    sets: &[DecorationSet<W>],
    parts: DisplayParts,
) -> Result<DisplayPlan<W>, EditError> {
    if sets.iter().any(|set| set.as_range_set().end() > text.len()) {
        return Err(EditError::InvalidRange);
    }
    let sets: Vec<_> = sets.iter().map(DecorationSet::as_range_set).collect();
    let mut builder = DisplayBuilder {
        text,
        blocks: Vec::new(),
        parts,
        line_classes: Vec::new(),
        pending_line_classes: String::new(),
        marks: Vec::new(),
        open_marks: Vec::new(),
    };
    RangeSet::spans(&sets, 0, text.len(), &mut builder, None);
    builder.ensure_covered(text.len());
    Ok(DisplayPlan {
        blocks: builder.blocks,
        line_classes: builder.line_classes,
        marks: builder.marks,
    })
}

struct DisplayBuilder<'a, W> {
    text: &'a Text,
    blocks: Vec<DisplayBlock<W>>,
    parts: DisplayParts,
    line_classes: Vec<(usize, String)>,
    // Line points wait for the next text, widget, stored break, or EOF.
    // Only a new display line can take the pending classes.
    pending_line_classes: String,
    marks: Vec<DisplayMark>,
    open_marks: Vec<usize>,
}

impl<W: PartialEq> DisplayBuilder<'_, W> {
    fn push_line(&mut self, at: usize) {
        self.open_marks.clear();
        if !self.pending_line_classes.is_empty() {
            self.line_classes.push((
                self.blocks.len(),
                std::mem::take(&mut self.pending_line_classes),
            ));
        }
        self.blocks.push(DisplayBlock {
            range: at..at,
            break_after: false,
            kind: DisplayBlockKind::Line(Vec::new()),
        });
    }

    fn push_inline(&mut self, run: DisplayRun<W>, active: &[&Decoration<W>], open_start: usize) {
        let span = match &run {
            DisplayRun::Text(range) | DisplayRun::Widget { range, .. } => range,
        };
        if !self.blocks.last().is_some_and(|block| {
            !block.break_after && matches!(block.kind, DisplayBlockKind::Line(_))
        }) {
            self.push_line(span.start);
        }
        self.pending_line_classes.clear();
        let block = self.blocks.len() - 1;
        self.blocks[block].range.end = span.end;
        let index = self.line_runs(block).len();
        let same_path = self.parts != DisplayParts::MarkNesting
            || self.ensure_marks(active, open_start, block, index);
        let runs = self.line_runs(block);
        if same_path
            && let (Some(DisplayRun::Text(last)), DisplayRun::Text(next)) = (runs.last_mut(), &run)
            && last.end == next.start
        {
            last.end = next.end;
            return;
        }
        runs.push(run);
        for &id in &self.open_marks {
            self.marks[id].runs.end = index + 1;
        }
    }

    fn line_runs(&mut self, block: usize) -> &mut Vec<DisplayRun<W>> {
        let DisplayBlockKind::Line(runs) = &mut self.blocks[block].kind else {
            unreachable!("expected an open display line");
        };
        runs
    }

    fn ensure_marks(
        &mut self,
        active: &[&Decoration<W>],
        open_start: usize,
        block_index: usize,
        run_index: usize,
    ) -> bool {
        let classes = active.iter().rev().map(|deco| {
            let DecorationKind::Mark(mark) = deco.kind() else {
                unreachable!("only marks span text");
            };
            mark.class()
        });
        let same = classes
            .clone()
            .take(open_start)
            .zip(&self.open_marks)
            .take_while(|(class, id)| *class == self.marks[**id].class)
            .count();
        if same == active.len() && same == self.open_marks.len() {
            return true;
        }
        self.open_marks.truncate(same);
        for class in classes.skip(same) {
            let id = self.marks.len();
            self.marks.push(DisplayMark {
                block_index,
                runs: run_index..run_index,
                class: class.into(),
                parent: self.open_marks.last().copied(),
            });
            self.open_marks.push(id);
        }
        false
    }

    fn ensure_covered(&mut self, at: usize) {
        if !self.blocks.last().is_some_and(|block| {
            !block.break_after
                && match &block.kind {
                    DisplayBlockKind::Line(_) => true,
                    // An after-widget or an inclusive replacement covers its end.
                    DisplayBlockKind::Widget(decoration) => decoration.end_side() > 0,
                }
        }) {
            self.push_line(at);
        }
        self.pending_line_classes.clear();
    }
}

impl<W: PartialEq> SpanIterator<Decoration<W>> for DisplayBuilder<'_, W> {
    fn span(&mut self, mut from: usize, to: usize, active: &[&Decoration<W>], open_start: usize) {
        let start = from;
        while from < to {
            let line_end = self.text.line_at(from).expect("in-bounds span").range.end;
            let end = to.min(line_end);
            if from < end {
                let open = if from == start {
                    open_start
                } else {
                    active.len()
                };
                self.push_inline(DisplayRun::Text(from..end), active, open);
            }
            if end == to {
                break;
            }
            self.ensure_covered(end);
            self.blocks.last_mut().expect("covered break").break_after = true;
            from = end + 1;
        }
    }

    fn point(
        &mut self,
        from: usize,
        to: usize,
        decoration: &Decoration<W>,
        active: &[&Decoration<W>],
        open_start: usize,
        _: usize,
    ) {
        if decoration.block_placement().is_some() {
            if decoration.start_side() > 0 {
                self.ensure_covered(from);
            }
            self.blocks.push(DisplayBlock {
                range: from..to,
                break_after: false,
                kind: DisplayBlockKind::Widget(decoration.clone()),
            });
            self.pending_line_classes.clear();
            self.open_marks.clear();
        } else if matches!(
            decoration.kind(),
            DecorationKind::Widget { .. } | DecorationKind::Replace { .. }
        ) {
            self.push_inline(
                DisplayRun::Widget {
                    range: from..to,
                    decoration: decoration.clone(),
                },
                active,
                open_start,
            );
        } else if self.parts != DisplayParts::Geometry
            && let DecorationKind::Line(line) = decoration.kind()
            && !line.class().is_empty()
        {
            if !self.pending_line_classes.is_empty() {
                self.pending_line_classes.push(' ');
            }
            self.pending_line_classes.push_str(line.class());
        }
    }
}
