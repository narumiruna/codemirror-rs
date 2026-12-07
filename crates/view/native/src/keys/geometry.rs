use crate::{TEXT_DIRECTION, layout::Frame};
use codemirror_rs::{
    Assoc,
    utf16::{
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        commands::{
            GroupGeometry, LineBoundaryGeometry, bidi_group_geometry, wrapped_block_geometry,
        },
        view::{
            EditorView,
            display::blocks::LineBlock,
            keymap::{KeyEvent, KeyResult},
        },
    },
    view::bidi::Direction,
};
use std::time::Duration;

#[cfg(test)]
mod tests;

pub(super) fn dispatch(
    dispatcher: &mut CommandKeyDispatcher,
    view: &mut EditorView,
    frame: Option<&Frame>,
    event: KeyEvent<'_>,
    now: Duration,
    completion_visible_rows: Option<usize>,
) -> KeyResult {
    let state = view.state().clone();
    let direction = state.facet(&TEXT_DIRECTION).ok().map(|d| *d);
    let mut horizontal = direction.map(|d| bidi_group_geometry(&state, move |_| d));
    let frame = frame.filter(|f| f.content.matches(&state));
    let mut fold_block = frame.map(|f| move |at| Some(measured_block(f, at)?.range.clone()));
    let mut boundary = frame
        .filter(|f| {
            state.selection().ranges().iter().all(|r| {
                text_block(f, r.head()).is_some()
                    && (!r.undirectional() || text_block(f, r.anchor()).is_some())
            })
        })
        .zip(direction)
        .map(|(frame, base)| {
            wrapped_block_geometry(
                &state,
                move |at| Some(text_block(frame, at)?.range.clone()),
                move |at, dir| row_edge(frame, at, dir, base),
            )
        });

    dispatcher
        .dispatch(
            view,
            "editor",
            event,
            now,
            CommandGeometry {
                main_direction: direction,
                horizontal: horizontal.as_mut().map(|g| g as &mut dyn GroupGeometry),
                line_boundary: boundary
                    .as_mut()
                    .map(|g| g as &mut dyn LineBoundaryGeometry),
                fold_line_block_at: fold_block.as_mut().map(|f| f as &mut dyn FnMut(_) -> _),
                completion_visible_rows,
                ..Default::default()
            },
        )
        .map(|result| result.key)
        .unwrap_or_else(|error| {
            codemirror_view::view::utf16::log_exception(
                view.state(),
                &codemirror_view::ViewException::new(error.to_string()).with_context("native key"),
            );
            KeyResult::default()
        })
}

// Offscreen block heights are estimates. Use only measured blocks.
fn measured_block(frame: &Frame, at: usize) -> Option<&LineBlock> {
    let blocks = frame.content.lines();
    let block = blocks.get(blocks.partition_point(|b| b.range.end < at))?;
    frame.covers(block.y.clone()).then_some(block)
}

// The wrapped-block adapter accepts inline replacements, but not composite
// lines with block widgets.
fn text_block(frame: &Frame, at: usize) -> Option<&LineBlock> {
    let block = measured_block(frame, at)?;
    matches!(block.parts.as_slice(), [part] if part.widget.is_none()).then_some(block)
}

fn row_edge(frame: &Frame, at: usize, dir: Assoc, base: Direction) -> Option<(usize, Assoc)> {
    let block = text_block(frame, at)?;
    let rows = frame.content.rows();
    let rows = rows.get(
        rows.partition_point(|r| r.y.end <= block.y.start)
            ..rows.partition_point(|r| r.y.start < block.y.end),
    )?;
    let row = if at == block.range.end {
        rows.last()?
    } else {
        rows.iter()
            .find(|r| r.cells.iter().any(|c| c.range.contains(&at)))?
    };
    // Cells are in paint order. Their source offsets can run right to left.
    let right = (dir == Assoc::After) == (base == Direction::Ltr);
    let cell = if right {
        row.cells.last()?
    } else {
        row.cells.first()?
    };
    Some(if right != cell.rtl {
        (cell.range.end, Assoc::Before)
    } else {
        (cell.range.start, Assoc::After)
    })
}
