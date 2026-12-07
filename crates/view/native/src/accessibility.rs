//! Publish rendered text to AccessKit in logical order. Never send hidden
//! replacement text, or synthesize a caret in an unmeasured paragraph.
use crate::NativeEditor;
use accesskit::{ActionData, Node, NodeId, TextPosition, TextSelection};
use codemirror_state::utf16::{EditorSelection, EditorState, TransactionSpec};
use codemirror_view::view::utf16::display::geometry::{CellKind, MeasuredContent};
use gpui::{prelude::*, *};
use std::{cell::RefCell, ops::Range, rc::Rc};

#[derive(Default, Clone)]
pub(super) struct TextSurface(Rc<RefCell<Option<MeasuredContent>>>);
impl TextSurface {
    pub fn measured(&self, content: &MeasuredContent) {
        self.0.replace(Some(content.clone()));
    }
    pub fn root(
        &self,
        state: EditorState,
        overlay: Option<crate::OverlayAccessibility>,
        cx: &Context<NativeEditor>,
    ) -> Stateful<Div> {
        let content = self.clone();
        let entity = cx.entity().downgrade();
        let snapshot = state.snapshot_identity();
        let positions = Rc::new(RefCell::new(Vec::<(NodeId, Vec<usize>)>::new()));
        let shown = positions.clone();
        div()
            .id("cm-editor")
            .role(Role::MultilineTextInput)
            .a11y_synthetic_children(move |tree| {
                let sample = content.0.borrow();
                let Some(frame) = sample.as_ref().filter(|f| f.matches(&state)) else {
                    return;
                };
                if state.read_only() {
                    tree.parent_node().set_read_only();
                }
                let mut shown = shown.borrow_mut();
                shown.clear();
                for r in text_ranges(frame, state.text().len()) {
                    let id = tree.synthetic_node_id((r.start, r.end));
                    let mut text = String::new();
                    let mut boundaries = vec![r.start];
                    let mut lengths = vec![];
                    for ch in char::decode_utf16(state.text().iter_units(r).unwrap()) {
                        let ch = ch.unwrap_or(char::REPLACEMENT_CHARACTER);
                        text.push(ch);
                        lengths.push(ch.len_utf8() as u8);
                        boundaries.push(boundaries.last().unwrap() + ch.len_utf16());
                    }
                    let mut run = Node::new(Role::TextRun);
                    run.set_value(text);
                    run.set_character_lengths(lengths);
                    if tree.push_child(id, run) {
                        shown.push((id, boundaries));
                    }
                }
                let position = |at| {
                    shown.iter().find_map(|(id, offsets)| {
                        Some(TextPosition {
                            node: *id,
                            character_index: offsets.binary_search(&at).ok()?,
                        })
                    })
                };
                let s = state.selection().main();
                if let (Some(anchor), Some(focus)) = (position(s.anchor()), position(s.head())) {
                    tree.parent_node()
                        .set_text_selection(TextSelection { anchor, focus });
                }
                if let Some(overlay) = overlay {
                    overlay(tree);
                }
            })
            .on_a11y_action(AccessibleAction::SetTextSelection, move |data, w, cx| {
                let Some(ActionData::SetTextSelection(s)) = data else {
                    return;
                };
                let shown = positions.borrow();
                let offset = |p: TextPosition| {
                    shown
                        .iter()
                        .find(|(id, _)| *id == p.node)?
                        .1
                        .get(p.character_index)
                        .copied()
                };
                let (Some(anchor), Some(head)) = (offset(s.anchor), offset(s.focus)) else {
                    return;
                };
                let _ = entity.update(cx, |e, cx| {
                    if !snapshot.matches(e.view.state()) || e.marked_range().is_some() {
                        return;
                    }
                    let selection = EditorSelection::single(anchor, head);
                    if e.view
                        .dispatch(&[TransactionSpec {
                            selection: Some(&selection),
                            user_event: Some("select"),
                            ..Default::default()
                        }])
                        .is_ok()
                    {
                        e.focus_handle(cx).focus(w, cx);
                        cx.notify();
                    }
                });
            })
    }
}

fn text_ranges(frame: &MeasuredContent, len: usize) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = vec![];
    let lines = frame.lines();
    for row in frame.rows() {
        let Some(line) = lines.get(lines.partition_point(|l| l.range.end < row.start)) else {
            continue;
        };
        let mut cells = row.cells.iter().collect::<Vec<_>>();
        cells.sort_by_key(|c| (c.range.start, c.range.end));
        let start = ranges.len();
        let mut join = false;
        for c in cells {
            if c.kind != CellKind::Text {
                join = false;
                continue;
            }
            if join && let Some(last) = ranges.last_mut().filter(|r| r.end == c.range.start) {
                last.end = c.range.end;
            } else {
                ranges.push(c.range.clone());
            }
            join = true;
        }
        if row.cells.is_empty() {
            ranges.push(row.start..row.start);
        }
        if row.y.end == line.y.end && line.range.end < len {
            if let Some(last) = ranges
                .get_mut(start..)
                .and_then(|s| s.last_mut())
                .filter(|r| r.end == line.range.end)
            {
                last.end += 1;
            } else {
                ranges.push(line.range.end..line.range.end + 1);
            }
        }
    }
    ranges
}
