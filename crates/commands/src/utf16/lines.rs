use std::ops::Range;

use codemirror_state::{
    Assoc, EditError,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, RangeEdit, SelectionRange, Text,
        TextInput, TransactionPlan,
    },
};

use codemirror_language::utf16::is_indent_whitespace;

use super::{motion_atoms::MotionAtoms, plan_with_selection, vertical::VerticalGeometry};

/// Select each block of touched stored lines, including the following break
/// if present. Adjacent blocks merge. A nonempty selection ending at a line
/// start does not select that line. The first range becomes primary. This
/// selection-only command does not request reveal and works in read-only states.
pub fn select_line(state: &EditorState) -> Result<TransactionPlan, EditError> {
    let length = state.text().len();
    let ranges = selected_blocks(state)?
        .into_iter()
        .map(|block| {
            EditorSelection::undirectional_range(
                block.lines.start,
                (block.lines.end + 1).min(length),
            )
        })
        .collect();
    let selection = EditorSelection::new(ranges, 0)?;
    Ok(plan_with_selection(
        ChangeSet::of(length, [])?,
        selection,
        "select",
        false,
    ))
}

/// Copy each selected block of stored lines and keep the selection in the top
/// copy. Return `None` when read-only. Copy text is joined with LF, then
/// reparsed with the state's separator together with the adjoining separator.
/// The plan requests reveal and carries `input.copyline`.
pub fn copy_line_up(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    copy_line(state, false)
}

/// Copy each selected block of stored lines and keep the selection in the
/// bottom copy. Otherwise follow the rules of [`copy_line_up`].
pub fn copy_line_down(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    copy_line(state, true)
}

fn copy_line(state: &EditorState, down: bool) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let changes = selected_blocks(state)?
        .into_iter()
        .map(|block| {
            let at = if down {
                block.lines.start
            } else {
                block.lines.end
            };
            Ok(Change::new(
                at..at,
                reparse_with_break(state, block.lines, down)?,
            ))
        })
        .collect::<Result<Vec<_>, EditError>>()?;
    let changes = ChangeSet::of(state.text().len(), changes)?;
    let assoc = if down { Assoc::After } else { Assoc::Before };
    let selection = state.selection().map(&changes, assoc)?;
    Ok(Some(plan_with_selection(
        changes,
        selection,
        "input.copyline",
        true,
    )))
}

/// Delete the touched stored-line blocks. Before editing, move the carets
/// down in the starting layout. With wrap measurements, move half a default
/// line height past the block bottom instead of moving just one row. Skip
/// atomic ranges in the movement direction, then map the resulting selection
/// through the deletion. Return `None` for read-only or unavailable movement.
/// Return an error for invalid measurements or carets. The plan requests
/// reveal and carries the `delete.line` user event.
pub fn delete_line(
    state: &EditorState,
    geometry: &mut dyn VerticalGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let atoms = MotionAtoms::new(state)?;
    delete_line_by(state, |range| {
        let distance = geometry
            .delete_line_wrap(range.head(), range.assoc().unwrap_or(Assoc::After))
            .map(|measure| measure.distance())
            .transpose()?;
        geometry
            .move_vertically(range, Assoc::After, distance)
            .map(|target| atoms.skip(range, Some(target)))
            .transpose()
    })
}

/// Delete touched stored-line blocks, removing the preceding stored break,
/// or the following break for a block starting at the document start.
/// `move_down` supplies each range's downward movement in the starting host
/// layout, including its goal column. The command normalizes those ranges and
/// maps them through the deletion. Return `None` for a read-only state or
/// unavailable movement. The plan requests reveal and carries `delete.line`.
pub fn delete_line_with(
    state: &EditorState,
    mut move_down: impl FnMut(SelectionRange) -> Option<SelectionRange>,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    delete_line_by(state, |range| Ok(move_down(range)))
}

fn delete_line_by(
    state: &EditorState,
    mut move_down: impl FnMut(SelectionRange) -> Result<Option<SelectionRange>, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    let length = state.text().len();
    let changes = selected_blocks(state)?.into_iter().map(|block| {
        let mut range = block.lines;
        if range.start > 0 {
            range.start -= 1;
        } else if range.end < length {
            range.end += 1;
        }
        Change::new(range, Text::default())
    });
    let changes = ChangeSet::of(length, changes)?;
    let previous = state.selection();
    let mut ranges = Vec::with_capacity(previous.ranges().len());
    for &range in previous.ranges() {
        let Some(target) = move_down(range)? else {
            return Ok(None);
        };
        ranges.push(target);
    }
    if ranges.iter().any(|range| range.to() > length) {
        return Err(EditError::InvalidSelection);
    }
    let selection =
        EditorSelection::new(ranges, previous.main_index())?.map(&changes, Assoc::Before)?;
    Ok(Some(plan_with_selection(
        changes,
        selection,
        "delete.line",
        true,
    )))
}

/// Replace each selected range with one stored break and leave the caret
/// before it. Return `None` for a read-only state. The plan requests reveal
/// and carries the `input` user event.
pub fn split_line(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let line_break = Text::from_lines(&[&[], &[]])?;
    let edit = state
        .change_by_range(|range| replacement(state, range, line_break.clone(), range.from()))?;
    Ok(Some(plan_with_selection(
        edit.changes,
        edit.selection,
        "input",
        true,
    )))
}

/// Replace each selected range with the configured separator and move the
/// caret after it. Like the pinned low-level command, this does not check
/// read-only. The caller must check edit permission before dispatching.
pub fn insert_newline(state: &EditorState) -> Result<TransactionPlan, EditError> {
    let edit = state.replace_selection(TextInput::Units(state.line_break()))?;
    Ok(plan_with_selection(
        edit.changes,
        edit.selection,
        "input",
        true,
    ))
}

/// Replace each selected range with a newline and the leading ECMAScript
/// whitespace of its starting stored line. Parse the combined string with
/// the state's separator. Like [`insert_newline`], the caller must check edit
/// permission before dispatching. This command does not use language syntax.
pub fn insert_newline_keep_indent(state: &EditorState) -> Result<TransactionPlan, EditError> {
    let edit = state.change_by_range(|range| {
        let line = state
            .text()
            .line_at(range.from())
            .ok_or(EditError::InvalidSelection)?;
        let mut units = state.line_break().to_vec();
        units.extend(
            line.text
                .iter_units(0..line.text.len())?
                .take_while(|&unit| is_indent_whitespace(unit)),
        );
        let indent_length = units.len() - state.line_break().len();
        let head = range
            .from()
            .checked_add(1 + indent_length)
            .ok_or(EditError::LengthOverflow)?;
        replacement(state, range, state.to_text(&units)?, head)
    })?;
    Ok(plan_with_selection(
        edit.changes,
        edit.selection,
        "input",
        true,
    ))
}

pub(super) fn replacement(
    state: &EditorState,
    range: SelectionRange,
    text: Text,
    head: usize,
) -> Result<RangeEdit, EditError> {
    Ok(RangeEdit {
        changes: ChangeSet::of(
            state.text().len(),
            [Change::new(range.from()..range.to(), text)],
        )?,
        selection: EditorSelection::cursor(head, None, None, None),
        effects: Vec::new(),
    })
}

pub(super) struct LineBlock {
    pub(super) lines: Range<usize>,
    pub(super) selections: Range<usize>,
}

pub(super) fn selected_blocks(state: &EditorState) -> Result<Vec<LineBlock>, EditError> {
    let text = state.text();
    let mut blocks: Vec<LineBlock> = Vec::new();
    for (i, range) in state.selection().ranges().iter().enumerate() {
        let line_at = |pos| text.line_at(pos).ok_or(EditError::InvalidSelection);
        let start = line_at(range.from())?.range.start;
        let mut last = line_at(range.to())?;
        if !range.is_empty() && range.to() == last.range.start {
            last = line_at(
                range
                    .to()
                    .checked_sub(1)
                    .ok_or(EditError::InvalidSelection)?,
            )?;
        }
        let end = last.range.end;
        if let Some(block) = blocks.last_mut()
            && start <= block.lines.end + 1
        {
            block.lines.end = end;
            block.selections.end = i + 1;
        } else {
            blocks.push(LineBlock {
                lines: start..end,
                selections: i..i + 1,
            });
        }
    }
    Ok(blocks)
}

pub(super) fn reparse_with_break(
    state: &EditorState,
    lines: Range<usize>,
    break_at_end: bool,
) -> Result<Text, EditError> {
    // Text.slice treats a reversed pair (possible after unordered wire
    // ranges coalesce into one block) as empty at the starting offset.
    let content = state
        .text()
        .slice_units(lines.start..lines.end.max(lines.start), &[u16::from(b'\n')])?;
    let separator = state.line_break().iter().copied();
    let units: Vec<_> = if break_at_end {
        content.into_iter().chain(separator).collect()
    } else {
        separator.chain(content).collect()
    };
    state.to_text(&units)
}
