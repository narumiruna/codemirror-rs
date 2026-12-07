//! Merge sessions, projections, and syntax paint for unified deletion widgets.

pub use codemirror_merge::merge::*;

mod lossless;
pub use lossless::{mounted_deletion_lines_utf16, unified_merge_deletion_widget_utf16};

use std::{ops::Range, sync::LazyLock};

use crate::{
    ConfigurationError, EditorState, Extension, Facet, Text,
    language::{HighlightProperties, HighlightSpan, highlighting_for},
    language_data::parse_attached_language,
    theme_one_dark::highlight_configuration,
};

/// Paint options for the original text in a unified merge widget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeletionWidgetConfig {
    /// Parse the displayed slice using the installed language. Defaults to true.
    pub syntax_highlight_deletions: bool,
    /// Maximum original chunk length in logical UTF-16 units. Includes the final
    /// line break, even at EOF. The 6.13.0 browser widget fixes this limit at 3000.
    pub syntax_highlight_deletions_max_length: usize,
    /// Add the fine-grained changed-text fill. Defaults to true.
    pub highlight_changes: bool,
    /// Hide rows that can be displayed inline. Defaults to false.
    pub allow_inline_diffs: bool,
}

impl Default for DeletionWidgetConfig {
    fn default() -> Self {
        Self {
            syntax_highlight_deletions: true,
            syntax_highlight_deletions_max_length: 3000,
            highlight_changes: true,
            allow_inline_diffs: false,
        }
    }
}

impl DeletionWidgetConfig {
    fn first(values: &[&Self]) -> Self {
        values.first().map_or_else(Self::default, |value| **value)
    }

    /// Install the options alongside the unified merge. The first installation wins.
    pub fn extension(self) -> Extension {
        CONFIG.of(self)
    }
}

static CONFIG: LazyLock<Facet<DeletionWidgetConfig, DeletionWidgetConfig>> =
    LazyLock::new(|| Facet::new(DeletionWidgetConfig::first));

// The 6.13.0 widget does not syntax-highlight either part of a large block.
const GAP_LINE_DISTANCE: usize = 2000;

/// A complete visible widget. All positions use the coordinates of the merge API.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeletionWidget<G> {
    /// Insertion position in the draft.
    pub at: usize,
    pub lines: Vec<DeletionWidgetLine>,
    pub gap: Option<G>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeletionWidgetLine {
    /// Range in the original. A blank row has no paint runs.
    pub range: Range<usize>,
    pub runs: Vec<DeletionWidgetRun>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeletionWidgetRun {
    /// Nonempty range in the original. Runs cover the row without overlap or gaps.
    pub range: Range<usize>,
    pub syntax: HighlightProperties,
    /// Apply the deletion fill independently of syntax properties.
    pub changed: bool,
}

/// Plan a fresh widget from the installed merge, language attachment, and highlight
/// layers. Keep one deletion state per view to preserve gap expansion. Positions
/// are UTF-8 bytes. Only the original chunk's displayed text is parsed, never the
/// draft. As in the browser widget, scoped highlighters receive no language scope.
/// Large deletions that have an expansion control stay plain even after expansion.
pub fn unified_merge_deletion_widget(
    state: &EditorState,
    index: usize,
    deletions: &UnifiedMergeDeletionState,
) -> Result<Option<DeletionWidget<MergeDeletedGap>>, ConfigurationError> {
    let config = state.context().facet(&CONFIG)?;
    let Some(block) = deletions.plan(
        state,
        index,
        config.highlight_changes,
        config.allow_inline_diffs,
    )?
    else {
        return Ok(None);
    };
    let merge = unified_merge_state(state)?.expect("block requires a merge");
    let original = merge.original();
    let (layers, appearance) = highlight_configuration(state);
    let mut syntax = SyntaxPaint::default();
    if config.syntax_highlight_deletions
        && !layers.is_empty()
        && block.gap.is_none()
        && let (Some(first), Some(last)) = (block.lines.first(), block.lines.last())
        && original.line_at(last.range.end).unwrap().number
            - original.line_at(first.range.start).unwrap().number
            <= GAP_LINE_DISTANCE
        && let Some(text) = parser_input(
            original,
            &block.lines,
            config.syntax_highlight_deletions_max_length,
        )
        && let Some(parsed) = parse_attached_language(state, text)?
        && let Some(tags) = parsed.highlights(0..parsed.text().len())
    {
        syntax = SyntaxPaint::resolve(tags, |tags| {
            highlighting_for(&layers, tags, None, appearance)
        });
    }
    let lines = syntax.lines(
        block
            .lines
            .into_iter()
            .map(|line| (line.range, line.changed)),
    );
    Ok(Some(DeletionWidget {
        at: block.at,
        lines,
        gap: block.gap,
    }))
}

// sliceString joins the rows with LF but keeps content CR. Its offsets can
// differ from the original byte positions after the first row.
fn parser_input(original: &Text, lines: &[MergeDeletedLine], limit: usize) -> Option<Text> {
    let mut remaining = limit.checked_sub(lines.len())?; // one break per row, including virtual EOF
    let rows: Option<Vec<_>> = lines
        .iter()
        .map(|line| {
            let text = original.slice(line.range.clone())?;
            // One UTF-16 unit encodes at most three UTF-8 bytes. Do not scan
            // a very long line to reject it.
            if text.len() > remaining.saturating_mul(3) {
                return None;
            }
            remaining = remaining.checked_sub(text.encode_utf16().count())?;
            Some(text)
        })
        .collect();
    Some(Text::from_lines(&rows?))
}

#[derive(Default)]
struct SyntaxPaint {
    base: HighlightProperties,
    spans: Vec<(Range<usize>, HighlightProperties)>,
}

impl SyntaxPaint {
    fn resolve<'a>(
        tags: impl IntoIterator<Item = HighlightSpan<'a>>,
        style: impl Fn(&[crate::language::HighlightTag]) -> HighlightProperties,
    ) -> Self {
        let base = style(&[]);
        let spans = tags
            .into_iter()
            .filter_map(|span| {
                let paint = style(span.tags);
                (paint != base).then_some((span.range, paint))
            })
            .collect();
        Self { base, spans }
    }

    fn lines(
        self,
        lines: impl Iterator<Item = (Range<usize>, Vec<Range<usize>>)>,
    ) -> Vec<DeletionWidgetLine> {
        let mut source = 0;
        let mut spans = self.spans.as_slice();
        lines
            .map(|(range, changes)| {
                let mut changes = changes.as_slice();
                let mut runs: Vec<DeletionWidgetRun> = Vec::new();
                let mut pos = range.start;
                while pos < range.end {
                    let local = source + (pos - range.start);
                    spans = &spans[spans.partition_point(|(span, _)| span.end <= local)..];
                    changes = &changes[changes.partition_point(|span| span.end <= pos)..];
                    let mut len = range.end - pos;
                    let mut syntax = self.base;
                    if let Some((span, paint)) = spans.first() {
                        if span.start <= local {
                            syntax = *paint;
                            len = len.min(span.end - local);
                        } else {
                            len = len.min(span.start - local);
                        }
                    }
                    let changed = changes.first().is_some_and(|span| span.start <= pos);
                    if let Some(span) = changes.first() {
                        len = len.min(if changed { span.end } else { span.start } - pos);
                    }
                    if let Some(last) = runs
                        .last_mut()
                        .filter(|last| last.syntax == syntax && last.changed == changed)
                    {
                        last.range.end += len;
                    } else {
                        runs.push(DeletionWidgetRun {
                            range: pos..pos + len,
                            syntax,
                            changed,
                        });
                    }
                    pos += len;
                }
                source += range.len() + 1;
                DeletionWidgetLine { range, runs }
            })
            .collect()
    }
}
