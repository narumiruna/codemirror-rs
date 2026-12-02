use std::{num::NonZeroUsize, ops::Range};

use super::{CompletionOptionId, CompletionRow, DisplayedOption, Popup};

/// The bounded window of rows to draw, with global indices in the ranked list.
/// A disabled popup can retain this window while a provider refreshes.
/// The host measures and draws the popup. On a continuation hit, pass the
/// corresponding index to [`CompletionSession::set_selected_completion`](super::CompletionSession::set_selected_completion).
pub struct CompletionRenderPlan<'a> {
    /// UTF-8 byte position in the current document.
    pub anchor: usize,
    pub disabled: bool,
    /// The half-open range of option indices in `rows`, not counting headers.
    pub range: Range<usize>,
    pub total_options: usize,
    pub rows: Vec<CompletionRenderRow<'a>>,
}

impl CompletionRenderPlan<'_> {
    /// Select this index when the user clicks the continuation above the rows.
    pub fn previous_index(&self) -> Option<usize> {
        self.range.start.checked_sub(1)
    }

    /// Select this index when the user clicks the continuation below the rows.
    pub fn next_index(&self) -> Option<usize> {
        (self.range.end < self.total_options).then_some(self.range.end)
    }
}

/// A displayed option and its optional section header.
pub struct CompletionRenderRow<'a> {
    pub option: CompletionRow<'a>,
    /// Draw this header before the option. A noninitial window never draws a
    /// header before its first row, even if that row starts a new section.
    pub section_header: Option<&'a str>,
}

impl Popup {
    pub(super) fn selected_index(&self) -> Option<usize> {
        let selected = self.selected?;
        self.options.iter().position(|row| row.id == selected)
    }

    pub(super) fn select(&mut self, index: Option<usize>, limit: NonZeroUsize) -> bool {
        let next = if let Some(index) = index {
            let Some(option) = self.options.get(index) else {
                return false;
            };
            if !self.render_range.contains(&index) {
                self.render_range = window_around(self.options.len(), Some(index), limit);
            }
            Some(option.id)
        } else {
            None
        };
        if self.selected == next {
            return false;
        }
        self.selected = next;
        true
    }

    pub(super) fn render_plan(&self) -> CompletionRenderPlan<'_> {
        let range = self.render_range.clone();
        let mut previous_header = None;
        let rows = self.options[range.clone()]
            .iter()
            .enumerate()
            .map(|(offset, row)| {
                let option = row.as_row(self.selected);
                let section_header = option.item.section.as_ref().and_then(|(name, _)| {
                    let name = name.as_str();
                    ((offset > 0 || range.start == 0) && previous_header != Some(name))
                        .then_some(name)
                });
                if section_header.is_some() {
                    previous_header = section_header;
                }
                CompletionRenderRow {
                    option,
                    section_header,
                }
            })
            .collect();
        CompletionRenderPlan {
            anchor: self.anchor,
            disabled: self.disabled,
            range,
            total_options: self.options.len(),
            rows,
        }
    }
}

impl DisplayedOption {
    pub(super) fn as_row(&self, selected: Option<CompletionOptionId>) -> CompletionRow<'_> {
        CompletionRow {
            id: self.id,
            item: &self.items[self.id.index],
            selected: selected == Some(self.id),
            match_ranges: &self.match_ranges,
        }
    }
}

pub(super) fn window_around(
    total: usize,
    selected: Option<usize>,
    limit: NonZeroUsize,
) -> Range<usize> {
    let limit = limit.get();
    let index = selected.unwrap_or(0);
    if total <= limit {
        0..total
    } else if index <= total / 2 {
        let start = index / limit * limit;
        start..start + limit
    } else {
        // Count windows from the end so the last one contains a full page.
        let end = total - ((total - 1 - index) / limit * limit);
        end - limit..end
    }
}
