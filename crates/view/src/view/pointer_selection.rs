//! Default pointer selection planning from CodeMirror view 6.44.0.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ChangeDesc, EditError, EditorSelection, EditorState, Extension, Facet, MapMode,
    SelectionRange, Text, Transaction,
};
use codemirror_state::{ALLOW_MULTIPLE_SELECTIONS, LINE_SEPARATOR};

use super::keymap::{KeyModifiers, KeyPlatform};

/// Button, click count, and modifiers at the start of a pointer gesture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerClick {
    pub button: u8,
    pub detail: usize,
    pub modifiers: KeyModifiers,
    pub platform: KeyPlatform,
}

type AddPolicy = Arc<dyn Fn(&EditorState, PointerClick) -> bool + Send + Sync>;
static ADDS_RANGE: LazyLock<Facet<AddPolicy, Vec<AddPolicy>>> = LazyLock::new(Facet::collect);

/// Set whether a pointer gesture adds a selection range. The first policy in
/// precedence order wins. Without a policy, Command on macOS or Control on
/// other platforms adds the range. Multiple selections must be enabled.
pub fn click_adds_selection_range(
    policy: impl Fn(&EditorState, PointerClick) -> bool + Send + Sync + 'static,
) -> Extension {
    ADDS_RANGE.of(Arc::new(policy))
}

/// A byte position and the side reported by the host's pointer hit test.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerHit {
    pub position: usize,
    pub side: Assoc,
}

/// A default pointer selection gesture. The host routes custom styles first,
/// owns hit testing and scrolling, and decides when to start and end a
/// gesture, including when a click in the primary selection becomes a drag.
/// For active drags, use [`super::ScrollView::plan_pointer_auto_scroll`] to
/// compute edge-driven movement.
#[derive(Clone, Debug)]
pub struct PointerSelection {
    start: PointerHit,
    initial: EditorSelection,
    detail: usize,
    extend: bool,
    multiple: bool,
}

impl PointerSelection {
    /// Capture the start position, modifiers, and original selection. Only a
    /// primary button starts this default style.
    pub fn start(
        state: &EditorState,
        click: PointerClick,
        start: PointerHit,
    ) -> Result<Option<Self>, EditError> {
        if click.button != 0 {
            return Ok(None);
        }
        if !boundary(state.text(), start.position) {
            return Err(EditError::InvalidRange);
        }
        let cx = state.context();
        let multiple = *cx.facet(&ALLOW_MULTIPLE_SELECTIONS)? && {
            let policies = cx.facet(&ADDS_RANGE)?;
            policies.first().map_or_else(
                || match click.platform {
                    KeyPlatform::Mac => click.modifiers.meta,
                    _ => click.modifiers.control,
                },
                |policy| policy(state, click),
            )
        };
        Ok(Some(Self {
            start,
            initial: state.selection().clone(),
            detail: click.detail,
            extend: click.modifiers.shift,
            multiple,
        }))
    }

    /// Map the gesture through an accepted edit. Keep its start before any
    /// insertion there, and keep the mapped original selection as the baseline.
    /// End this gesture instead on typed input, or when replacing the state.
    pub fn map(&mut self, changes: &ChangeDesc) -> Result<(), EditError> {
        let position = changes
            .map_pos(self.start.position, Assoc::Before, MapMode::Simple)
            .ok_or(EditError::InvalidRange)?;
        let initial = self.initial.map_desc(changes)?;
        self.start.position = position;
        self.initial = initial;
        Ok(())
    }

    /// Plan a `select.pointer` transaction without editing text or requesting
    /// reveal. Call against the current state and mapped gesture. For triple
    /// clicks, `line_block` can supply the hit visual line (including folded
    /// joins). When it returns `None`, use the logical line. For other clicks,
    /// the callback is not called. Pass atomic ranges in host traversal order.
    /// When combining the start and current click ranges in a drag without
    /// Shift, derive the association from the range direction and retain the
    /// current click range's association (-1, 0, or 1) as the goal column.
    /// If the selection, including goal columns and caret associations, did
    /// not change, return `None` unless `force` is set (for example, when
    /// the view just gained focus).
    pub fn transaction(
        &self,
        state: &EditorState,
        hit: PointerHit,
        line_block: impl Fn(PointerHit) -> Option<Range<usize>>,
        atoms: &[Range<usize>],
        force: bool,
    ) -> Result<Option<Transaction>, EditError> {
        let text = state.text();
        if !boundary(text, self.start.position) || !boundary(text, hit.position) {
            return Err(EditError::InvalidRange);
        }
        let cx = state.context();
        let separator = cx.facet(&LINE_SEPARATOR)?;
        let lone_cr = separator.as_ref().as_deref().is_none_or(str::is_empty);
        let mut range = range_for_click(state, hit, self.detail, &line_block, lone_cr)?;
        if !self.extend && self.start.position != hit.position {
            let first = range_for_click(state, self.start, self.detail, &line_block, lone_cr)?;
            let from = first.range().start.min(range.range().start);
            let to = first.range().end.max(range.range().end);
            // The pinned range constructor receives the click association as its goal column.
            let goal = match range.assoc() {
                Some(Assoc::Before) => -1.0,
                None => 0.0,
                Some(Assoc::After) => 1.0,
            };
            let (anchor, head) = if from < range.range().start {
                (from, to)
            } else {
                (to, from)
            };
            range = EditorSelection::range(anchor, head, Some(goal), None, None);
        }
        let selection = if self.extend {
            self.initial.replace_range(
                self.initial.main_index(),
                self.initial
                    .main()
                    .extend(range.range().start, range.range().end, range.assoc()),
            )?
        } else if self.multiple {
            if self.detail == 1
                && let Some(without) = remove_range_at(&self.initial, hit.position)
            {
                without
            } else {
                self.initial.add_range(range, true)
            }
        } else {
            EditorSelection::new(vec![range], 0)?
        };
        if selection
            .ranges()
            .iter()
            .any(|range| !boundary(text, range.anchor()) || !boundary(text, range.head()))
        {
            return Err(EditError::InvalidSelection);
        }
        let selection = avoid_atoms(text, selection, atoms)?;
        Ok(
            (force || !selection.eq_with_assoc(state.selection())).then(|| {
                Transaction::default()
                    .with_selection(selection)
                    .with_user_event("select.pointer")
            }),
        )
    }
}

fn boundary(text: &Text, at: usize) -> bool {
    text.is_char_boundary(at) && !text.splits_raw_crlf(at)
}

fn logical_line(text: &Text, at: usize, lone_cr: bool) -> Option<Range<usize>> {
    let line = text.line_at(at)?;
    if !lone_cr || text.has_explicit_lines() {
        return Some(line.range);
    }
    let (before, after) = line.text.split_at_checked(at - line.range.start)?;
    let start = before
        .rfind('\r')
        .map_or(line.range.start, |i| line.range.start + i + 1);
    let end = after.find('\r').map_or(line.range.end, |i| at + i);
    Some(start..end)
}

fn range_for_click(
    state: &EditorState,
    hit: PointerHit,
    detail: usize,
    line_block: &impl Fn(PointerHit) -> Option<Range<usize>>,
    lone_cr: bool,
) -> Result<SelectionRange, EditError> {
    let at = hit.position;
    let text = state.text();
    if detail == 1 {
        return Ok(EditorSelection::cursor(at, Some(hit.side), None, None));
    }
    let line = logical_line(text, at, lone_cr).ok_or(EditError::InvalidRange)?;
    if detail == 2 {
        let content = text.slice(line.clone()).ok_or(EditError::InvalidRange)?;
        if content.is_empty() {
            return Ok(EditorSelection::cursor(at, None, None, None));
        }
        let group = state
            .char_categorizer(at)
            .group_at(content, at - line.start, hit.side)
            .ok_or(EditError::InvalidRange)?;
        return Ok(EditorSelection::undirectional_range(
            line.start + group.start,
            line.start + group.end,
        ));
    }
    let block = line_block(hit).unwrap_or(line);
    if !(block.start..=block.end).contains(&at)
        || ![block.start, block.end]
            .into_iter()
            .all(|pos| boundary(text, pos))
    {
        return Err(EditError::InvalidRange);
    }
    let logical = logical_line(text, block.end, lone_cr).ok_or(EditError::InvalidRange)?;
    let end = if block.end == logical.end {
        match &text.as_str().as_bytes()[block.end..] {
            [b'\r', b'\n', ..] => block.end + 2,
            [b'\r' | b'\n', ..] => block.end + 1,
            _ => block.end,
        }
    } else {
        block.end
    };
    Ok(EditorSelection::undirectional_range(block.start, end))
}

fn remove_range_at(selection: &EditorSelection, at: usize) -> Option<EditorSelection> {
    if selection.ranges().len() <= 1 {
        return None;
    }
    let mut ranges = selection.ranges().to_vec();
    let index = ranges
        .iter()
        .position(|range| (range.range().start..=range.range().end).contains(&at))?;
    ranges.remove(index);
    let main = selection.main_index();
    EditorSelection::new(
        ranges,
        if main == index {
            0
        } else {
            main - usize::from(main > index)
        },
    )
    .ok()
}

pub(super) fn avoid_atoms(
    text: &Text,
    selection: EditorSelection,
    atoms: &[Range<usize>],
) -> Result<EditorSelection, EditError> {
    if atoms.is_empty() {
        return Ok(selection);
    }
    if atoms
        .iter()
        .any(|r| r.start > r.end || !boundary(text, r.start) || !boundary(text, r.end))
    {
        return Err(EditError::InvalidRange);
    }
    let skip = |mut pos: usize, mut side: Option<Assoc>| {
        while let Some(atom) = atoms.iter().find(|r| r.start < pos && pos < r.end) {
            let side = *side.get_or_insert_with(|| {
                if editor_width(text, atom.start..pos) < editor_width(text, pos..atom.end) {
                    Assoc::Before
                } else {
                    Assoc::After
                }
            });
            pos = if side == Assoc::Before {
                atom.start
            } else {
                atom.end
            };
        }
        pos
    };
    let ranges = selection
        .ranges()
        .iter()
        .copied()
        .map(|range| {
            let r = range.range();
            if range.is_empty() {
                let pos = skip(r.start, None);
                if pos != r.start {
                    return EditorSelection::cursor(pos, Some(Assoc::Before), None, None);
                }
            } else if !range.undirectional() {
                let from = skip(r.start, Some(Assoc::Before));
                let to = skip(r.end, Some(Assoc::After));
                if from != r.start || to != r.end {
                    return if range.anchor() == r.start {
                        SelectionRange::new(from, to)
                    } else {
                        SelectionRange::new(to, from)
                    };
                }
            }
            range
        })
        .collect();
    EditorSelection::new(ranges, selection.main_index())
}

fn editor_width(text: &Text, range: Range<usize>) -> usize {
    let mut cursor = text
        .cursor_range(range.start, range.end)
        .expect("validated atom endpoints");
    let mut width = 0;
    while let Some(part) = cursor.next() {
        width += if cursor.line_break() {
            1
        } else {
            part.encode_utf16().count()
        };
    }
    width
}
