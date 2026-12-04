//! Plain-text planning from `copiedRange` and `doPaste` in View 6.44.0.
//! The host routes clipboard operations, checks permissions, and supplies text.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    Assoc, EditError, Transaction,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, Facet, RangeEdit,
        SnapshotIdentity, Text, TextInput, TransactionPlan,
    },
};

type Filter = Arc<dyn Fn(Vec<u16>, &EditorState) -> Vec<u16> + Send + Sync>;
type Filters = Facet<Filter, Vec<Filter>>;

static INPUT_FILTERS: LazyLock<Filters> = LazyLock::new(Facet::collect);
static OUTPUT_FILTERS: LazyLock<Filters> = LazyLock::new(Facet::collect);

type PasteHandler =
    Arc<dyn Fn(&EditorState, &[u16]) -> Result<Option<TransactionPlan>, EditError> + Send + Sync>;
static PASTE_HANDLERS: LazyLock<Facet<PasteHandler, Vec<PasteHandler>>> =
    LazyLock::new(Facet::collect);

/// Try a paste handler on the host's units before running input filters.
/// The first plan wins. An error stops routing. Handlers are not called in
/// a read-only state and must not run State hooks themselves.
pub fn clipboard_paste_handler(
    handler: impl Fn(&EditorState, &[u16]) -> Result<Option<TransactionPlan>, EditError>
    + Send
    + Sync
    + 'static,
) -> Extension {
    PASTE_HANDLERS.of(Arc::new(handler))
}

/// Filter the host's plain-text units before paste parsing. Filters run in
/// extension precedence order, each with the previous output and the same state.
pub fn clipboard_input_filter(
    filter: impl Fn(Vec<u16>, &EditorState) -> Vec<u16> + Send + Sync + 'static,
) -> Extension {
    INPUT_FILTERS.of(Arc::new(filter))
}

/// Filter the joined plain-text units before copying. Uses the same order as
/// [`clipboard_input_filter`]. The output does not change the cut ranges.
pub fn clipboard_output_filter(
    filter: impl Fn(Vec<u16>, &EditorState) -> Vec<u16> + Send + Sync + 'static,
) -> Extension {
    OUTPUT_FILTERS.of(Arc::new(filter))
}

fn filter_text(
    state: &EditorState,
    filters: &Filters,
    mut units: Vec<u16>,
) -> Result<Vec<u16>, EditError> {
    for filter in state.facet(filters)?.iter() {
        units = filter(units, state);
    }
    Ok(units)
}

/// Filtered plain text and its cut ranges in the starting snapshot.
#[derive(Debug)]
pub struct ClipboardCopy {
    source: SnapshotIdentity,
    text: Vec<u16>,
    ranges: Vec<Range<usize>>,
    linewise: bool,
}

impl ClipboardCopy {
    pub fn text(&self) -> &[u16] {
        &self.text
    }

    /// Original UTF-16 ranges. A whole line includes its following stored
    /// break, if any, but not its preceding break.
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    pub fn is_linewise(&self) -> bool {
        self.linewise
    }

    /// Plan deletion after recording a handled cut in clipboard memory. Use
    /// the exact copy snapshot. Read-only state permits copying but not deletion.
    /// Dispatch the plan's `as_spec()` against that snapshot to run State hooks.
    /// The cut maps the old selection; it does not set an explicit selection.
    pub fn cut_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        if !self.source.matches(state) {
            return Err(EditError::MismatchedSnapshot);
        }
        if state.context().read_only()? {
            return Ok(None);
        }
        let changes = ChangeSet::of(
            state.text().len(),
            self.ranges
                .iter()
                .cloned()
                .map(|r| Change::new(r, Text::default())),
        )?;
        Ok(Some(clipboard_plan(
            TransactionPlan::new(changes),
            "delete.cut",
        )))
    }
}

/// Host-owned memory shared across the views that share a clipboard scope.
#[derive(Debug, Default)]
pub struct ClipboardLinewiseMemory(Option<Vec<u16>>);

impl ClipboardLinewiseMemory {
    /// Record each handled copy or cut before dispatching a cut or transferring
    /// the text. An ordinary copy clears memory. A declined operation leaves it
    /// unchanged. Record a read-only cut as a copy, even with empty output.
    pub fn record_copy(&mut self, copy: &ClipboardCopy) {
        self.0 = copy.linewise.then(|| copy.text.clone());
    }
}

/// Plan a host-authorized copy or cut without editing or changing memory.
/// Ignore cursors if there are nonempty ranges. Otherwise copy each distinct
/// logical line once. Render stored breaks and join parts with the state's
/// separator, then filter the complete payload once. A filtered-empty ordinary
/// copy is declined; a linewise copy is handled even if empty.
pub fn plan_clipboard_copy(state: &EditorState) -> Result<Option<ClipboardCopy>, EditError> {
    let mut ranges = Vec::new();
    let mut parts = Vec::new();
    for range in state.selection().ranges().iter().filter(|r| !r.is_empty()) {
        let range = range.from()..range.to();
        parts.push(state.slice_doc(range.clone())?);
        ranges.push(range);
    }
    let linewise = ranges.is_empty();
    if linewise {
        let mut last_line = 0;
        for range in state.selection().ranges() {
            let line = state
                .text()
                .line_at(range.from())
                .ok_or(EditError::InvalidSelection)?;
            if line.number > last_line {
                parts.push(line.text.to_units());
                ranges.push(line.range.start..(line.range.end + 1).min(state.text().len()));
            }
            last_line = line.number;
        }
    }
    let text = filter_text(state, &OUTPUT_FILTERS, parts.join(state.line_break()))?;
    Ok((linewise || !text.is_empty()).then(|| ClipboardCopy {
        source: state.snapshot_identity(),
        text,
        ranges,
        linewise,
    }))
}

/// Plan a host-authorized paste of plain-text units. Return `None` for read-only
/// state before running handlers or input filters. Do not change memory or run State hooks.
/// Dispatch the plan's `as_spec()` against the same snapshot for normal hooks.
///
/// Distribute parsed lines if their count equals the selection count. With only
/// cursors, a linewise paste occurs if the parsed text rendered with LF equals
/// the exact remembered output. It inserts above each distinct logical line.
/// Extra cursors on that line keep their metadata and do not consume input lines.
pub fn plan_clipboard_paste(
    state: &EditorState,
    input: &[u16],
    memory: &ClipboardLinewiseMemory,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.context().read_only()? {
        return Ok(None);
    }
    for handler in state.facet(&PASTE_HANDLERS)?.iter() {
        if let Some(plan) = handler(state, input)? {
            return Ok(Some(plan));
        }
    }
    let input = filter_text(state, &INPUT_FILTERS, input.to_vec())?;
    let text = state.to_text(&input)?;
    let ranges = state.selection().ranges();
    let by_line = text.line_count() == ranges.len();
    let linewise = if let Some(copied) = &memory.0 {
        ranges.iter().all(|r| r.is_empty())
            && text.iter_units(0..text.len())?.eq(copied.iter().copied())
    } else {
        false
    };
    let edit = if !linewise && !by_line {
        state.replace_selection(TextInput::Text(&text))?
    } else {
        let mut last_start = None;
        let mut next_part = 1;
        let len = state.text().len();
        state.change_by_range(|range| {
            let target = if linewise {
                let line = state
                    .text()
                    .line_at(range.from())
                    .ok_or(EditError::InvalidSelection)?;
                let at = line.range.start;
                if last_start == Some(at) {
                    return Ok(RangeEdit {
                        changes: ChangeSet::of(len, [])?,
                        selection: range,
                        effects: Vec::new(),
                    });
                }
                last_start = Some(at);
                at..at
            } else {
                range.from()..range.to()
            };
            let part = by_line.then(|| {
                let line = text.line(next_part).expect("one input line per range");
                next_part += 1;
                line.text
            });
            let insert = if linewise {
                // Append to the raw string before parsing, not to the parsed Text.
                let mut units = part.map_or_else(|| input.clone(), |line| line.to_units());
                units.extend_from_slice(state.line_break());
                state.to_text(&units)?
            } else {
                part.expect("by-line paste")
            };
            let end = range
                .from()
                .checked_add(insert.len())
                .ok_or(EditError::LengthOverflow)?;
            Ok(RangeEdit {
                changes: ChangeSet::of(len, [Change::new(target, insert)])?,
                selection: EditorSelection::cursor(end, Some(Assoc::Before), None, None),
                effects: Vec::new(),
            })
        })?
    };
    Ok(Some(clipboard_plan(edit.into_plan(), "input.paste")))
}

fn clipboard_plan(mut plan: TransactionPlan, event: &str) -> TransactionPlan {
    plan.annotations
        .push(Transaction::user_event_annotation().of(event.to_owned()));
    plan.scroll_into_view = true;
    plan
}
