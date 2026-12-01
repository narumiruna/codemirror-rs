//! Command results and visual walks from the SHA-512-pinned npm packages.
//! Regenerate with `fixtures/commands_group_deletion.mjs`.

use std::{cell::Cell, ops::Range, sync::Arc};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditError, EditorSelection, EditorState, Extension, History,
    PHRASES, READ_ONLY, SelectionRange, Text,
    commands::visual::{
        self, VerticalDistance, VisualCursor, VisualDirection, VisualGeometry, VisualSelection,
    },
    line_projection::editor_line_extension,
    view::ANNOUNCE,
    word_characters,
};
use serde_json::Value;

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn span(value: &Value) -> Range<usize> {
    byte(&value[0])..byte(&value[1])
}

fn selection(ranges: &Value, main: &Value) -> EditorSelection {
    EditorSelection::new(
        ranges
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| SelectionRange::new(byte(&pair[0]), byte(&pair[1])))
            .collect(),
        byte(main),
    )
    .unwrap()
}

#[derive(Default)]
struct Layout<'a> {
    atoms: Vec<Vec<Range<usize>>>,
    walk: &'a [Value],
    used: Cell<usize>,
}

impl VisualGeometry for Layout<'_> {
    fn move_by_char(
        &self,
        start: VisualCursor,
        direction: VisualDirection,
        accept: Option<&mut dyn FnMut(&str) -> bool>,
    ) -> Option<VisualCursor> {
        let index = self.used.get();
        self.used.set(index + 1);
        let call = self.walk.get(index)?;
        assert_eq!(direction, VisualDirection::Forward);
        assert_eq!(start.head, byte(&call["start"]));
        let accept = accept.expect("group deletion uses a cluster predicate");
        for pair in call["clusters"].as_array().unwrap() {
            let cluster = pair[0].as_str().unwrap();
            assert_eq!(
                accept(cluster),
                pair[1].as_bool().unwrap(),
                "cluster {cluster:?}"
            );
        }
        Some(VisualCursor::new(byte(&call["target"])))
    }

    fn atomic_ranges(&self) -> &[Vec<Range<usize>>] {
        &self.atoms
    }

    fn move_vertical(
        &self,
        _: VisualCursor,
        _: VisualDirection,
        _: VerticalDistance,
    ) -> VisualCursor {
        panic!("not used by group deletion")
    }

    fn line_boundary(&self, _: VisualCursor, _: VisualDirection) -> VisualCursor {
        panic!("not used by group deletion")
    }
}

#[test]
fn group_deletion_matches_pinned_atomic_and_visual_behavior() {
    for line in include_str!("fixtures/commands_group_deletion.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let before = selection(&row["before"], &row["main"]);
        let chars: Arc<str> = Arc::from(row["wordChars"].as_str().unwrap());
        let phrases = [(
            "Selection deleted".to_owned(),
            "Selected text removed".to_owned(),
        )];
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(before.clone()),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                READ_ONLY.of(row["readOnly"].as_bool().unwrap()),
                PHRASES.of(Arc::new(phrases.into())),
                word_characters(move |_, _| Some(Arc::clone(&chars))),
                editor_line_extension(),
            ]),
        )
        .unwrap();
        let layout = Layout {
            atoms: row["atoms"]
                .as_array()
                .unwrap()
                .iter()
                .map(|set| set.as_array().unwrap().iter().map(span).collect())
                .collect(),
            walk: row["calls"].as_array().unwrap(),
            ..Layout::default()
        };
        let run = match row["command"].as_str().unwrap() {
            "backward" => visual::delete_group_backward,
            "forward" => visual::delete_group_forward,
            "windows" => visual::delete_group_forward_win,
            _ => panic!("unknown command for {name}"),
        };
        let visual = VisualSelection::from_selection(&before);
        let edit = run(&state, &layout, &visual).unwrap();
        assert_eq!(edit.is_some(), row["handled"].as_bool().unwrap(), "{name}");
        assert_eq!(
            layout.used.get(),
            layout.walk.len(),
            "{name}: visual queries"
        );
        let Some(edit) = edit else { continue };
        assert_eq!(edit.user_event(), row["event"].as_str(), "{name}: event");
        assert_eq!(
            edit.scroll_into_view(),
            row["scroll"].as_bool().unwrap(),
            "{name}: scroll"
        );
        let announcement = edit
            .effects()
            .iter()
            .find_map(|effect| effect.get(&ANNOUNCE));
        assert_eq!(
            announcement.map(String::as_str),
            row["announcement"].as_str(),
            "{name}: announcement"
        );
        let changes: Vec<_> = edit
            .changes()
            .changes()
            .map(|(range, insert)| {
                assert!(
                    insert.is_empty(),
                    "{name}: group deletion only removes text"
                );
                range.clone()
            })
            .collect();
        assert_eq!(
            changes,
            row["changes"]
                .as_array()
                .unwrap()
                .iter()
                .map(span)
                .collect::<Vec<_>>(),
            "{name}: edits"
        );
        let after = selection(&row["after"], &row["afterMain"]);
        let output = row["output"].as_str().unwrap();
        let mut history = History::new(state);
        history.update(edit, (), |_| (None, ())).unwrap();
        assert_eq!(history.state().text().as_str(), output, "{name}: text");
        assert_eq!(history.state().selection(), &after, "{name}: selection");
        let expected_assocs = row["afterAssoc"].as_array().unwrap();
        let assert_assocs = |selection: &EditorSelection| {
            let assocs: Vec<_> = selection
                .ranges()
                .iter()
                .map(|range| match range.assoc() {
                    Some(Assoc::Before) => Value::from(-1),
                    None => Value::from(0),
                    Some(Assoc::After) => Value::from(1),
                })
                .collect();
            assert_eq!(&assocs, expected_assocs, "{name}: caret association");
        };
        assert_assocs(history.state().selection());
        assert_eq!(history.undo_depth(), 1, "{name}: one undo step");
        assert_eq!(history.undo(), Some(()), "{name}: undo");
        assert_eq!(
            history.state().text().as_str(),
            source,
            "{name}: restored bytes"
        );
        assert_eq!(
            history.state().selection(),
            &before,
            "{name}: restored selection"
        );
        assert_eq!(history.redo(), Some(()), "{name}: redo");
        assert_eq!(
            history.state().text().as_str(),
            output,
            "{name}: redone bytes"
        );
        assert_eq!(
            history.state().selection(),
            &after,
            "{name}: redone selection"
        );
        assert_assocs(history.state().selection());
    }
}

#[test]
fn group_deletion_does_not_partially_handle_a_missing_visual_walk() {
    let before = EditorSelection::new(
        vec![SelectionRange::new(0, 0), SelectionRange::new(3, 3)],
        1,
    )
    .unwrap();
    let state = EditorState::create_from_text(
        Text::new("ab cd"),
        Some(before.clone()),
        ALLOW_MULTIPLE_SELECTIONS.of(true),
    )
    .unwrap();
    // The first caret has a valid target; the second is unsupported.
    let calls = [
        serde_json::json!({"start": 0, "target": 3, "clusters": [["a", true], ["b", true], [" ", true], ["c", false]]}),
    ];
    let layout = Layout {
        walk: &calls,
        ..Layout::default()
    };
    assert!(
        visual::delete_group_forward_win(
            &state,
            &layout,
            &VisualSelection::from_selection(&before)
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(layout.used.get(), 2);
    assert_eq!(state.text().as_str(), "ab cd");
    assert_eq!(state.selection(), &before);
}

#[test]
fn group_deletion_validates_layout_positions() {
    let state = EditorState::new("😀 text");
    let selection = VisualSelection::from_selection(state.selection());
    let layout = Layout {
        atoms: vec![vec![Range { start: 1, end: 4 }]],
        ..Layout::default()
    };
    assert_eq!(
        visual::delete_group_forward(&state, &layout, &selection).unwrap_err(),
        EditError::InvalidRange
    );
    let calls = [serde_json::json!({"start": 0, "target": 1, "clusters": [["😀", true]]})];
    let layout = Layout {
        walk: &calls,
        ..Layout::default()
    };
    assert_eq!(
        visual::delete_group_forward_win(&state, &layout, &selection).unwrap_err(),
        EditError::InvalidSelection
    );
    let stale = VisualSelection::from_selection(&EditorSelection::single(4, 4));
    assert_eq!(
        visual::delete_group_backward(&state, &layout, &stale).unwrap_err(),
        EditError::InvalidSelection
    );
}

#[test]
fn atom_expansion_keeps_native_line_break_safeguards() {
    let state_at = |doc, at| {
        EditorState::create_from_text(
            Text::new(doc),
            Some(EditorSelection::single(at, at)),
            editor_line_extension(),
        )
        .unwrap()
    };
    // Snapping the target reaches between CR and LF. Delete the full pair.
    let mut state = state_at("a\r\nb", 0);
    let selection = VisualSelection::from_selection(state.selection());
    let layout = Layout {
        atoms: vec![vec![Range { start: 0, end: 2 }]],
        ..Layout::default()
    };
    let edit = visual::delete_group_forward(&state, &layout, &selection)
        .unwrap()
        .unwrap();
    state.update(edit).unwrap();
    assert_eq!(state.text().as_str(), "b");

    // Snapping past the punctuation would also remove it and join independent breaks.
    let state = state_at("a\rX!\nb", 2);
    let selection = VisualSelection::from_selection(state.selection());
    let layout = Layout {
        atoms: vec![vec![Range { start: 2, end: 4 }]],
        ..Layout::default()
    };
    assert!(
        visual::delete_group_forward(&state, &layout, &selection)
            .unwrap()
            .is_none()
    );
    assert_eq!(state.text().as_str(), "a\rX!\nb");
}
