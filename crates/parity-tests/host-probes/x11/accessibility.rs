use accesskit::{ActionData, Node, TextPosition, TextSelection};
use codemirror_rs::{
    EditorSelection, EditorState,
    view::input::{ObservedSelection, SelectionOrigin, plan_observed_selection},
};
use gpui::{A11ySubtreeBuilder, App, Context, Role, WeakEntity, Window};
use std::time::Duration;

use crate::PaintProbe;

pub fn text(state: &EditorState) -> impl FnOnce(&mut A11ySubtreeBuilder<'_>) + 'static + use<> {
    let source = state.text().clone();
    let selection = state.selection().main();
    move |tree| {
        let mut run = Node::new(Role::TextRun);
        run.set_value(source.as_str());
        run.set_character_lengths(
            source
                .as_str()
                .chars()
                .map(|ch| ch.len_utf8() as u8)
                .collect::<Vec<_>>(),
        );
        let node = tree.synthetic_node_id(0);
        if tree.push_child(node, run) {
            let position = |at| TextPosition {
                node,
                character_index: source.as_str()[..at].chars().count(),
            };
            tree.parent_node().set_text_selection(TextSelection {
                anchor: position(selection.anchor()),
                focus: position(selection.head()),
            });
        }
    }
}

pub fn selection(
    entity: WeakEntity<PaintProbe>,
) -> impl FnMut(Option<&ActionData>, &mut Window, &mut App) {
    move |data, window, app| {
        if let Some(ActionData::SetTextSelection(selection)) = data {
            let _ = entity.update(app, |view, cx| {
                view.accessible_selection(selection, window, cx)
            });
        }
    }
}

impl PaintProbe {
    fn accessible_selection(
        &mut self,
        selection: &TextSelection,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.setup.view_mut();
        let state = view.state();
        let source = state.text().as_str();
        let boundary = |index| {
            source
                .char_indices()
                .map(|(byte, _)| byte)
                .chain([source.len()])
                .nth(index)
        };
        let (Some(anchor), Some(head)) = (
            boundary(selection.anchor.character_index),
            boundary(selection.focus.character_index),
        ) else {
            return;
        };
        if selection.anchor.node != selection.focus.node {
            return;
        }
        let range = EditorSelection::range(anchor, head, None, None, None);
        let Some(transaction) = plan_observed_selection(
            state,
            ObservedSelection {
                range,
                focused: self.focus.is_focused(window),
                editable: true,
                composing: self.marked.is_some(),
                last_origin: Some((SelectionOrigin::Keyboard, Duration::ZERO)),
                atoms: &[],
            },
        )
        .unwrap() else {
            return;
        };
        view.update(transaction, (), |_| (None, ())).unwrap();
        cx.notify();
    }
}
