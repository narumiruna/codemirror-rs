use codemirror_rs::{
    EditError,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, SelectionRange, StateConfig, Text,
        TextInput, TransactionSpec,
        view::{
            active_lines::{
                active_line_decorations, active_line_gutter_markers, highlight_active_line,
                highlight_active_line_gutter,
            },
            decorations::DecorationKind,
        },
    },
};
use serde_json::{Value, json};

fn extension(mode: u8) -> Extension {
    Extension::group([
        if mode & 1 != 0 {
            highlight_active_line()
        } else {
            Extension::default()
        },
        if mode & 2 != 0 {
            highlight_active_line_gutter()
        } else {
            Extension::default()
        },
    ])
}

#[test]
fn active_line_and_gutter_marks_match_pinned_view_queries() {
    for row in include_str!("fixtures/unit_active_lines.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let name = &case["name"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(case["lines"].clone()).unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(case["selection"].clone()).unwrap();
        let block: Option<[usize; 2]> = serde_json::from_value(case["block"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let config = Compartment::new();
        let before = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::new(
                ranges
                    .into_iter()
                    .map(|[a, h]| SelectionRange::new(a, h))
                    .collect(),
                0,
            )
            .unwrap(),
            Extension::group([
                StateConfig::new(&[124, 124], true).into(),
                config.of(extension(3)),
            ]),
        )
        .unwrap();
        for step in case["steps"].as_array().unwrap() {
            let mode: u8 = serde_json::from_value(step["mode"].clone()).unwrap();
            let use_block = step["useBlock"].as_bool().unwrap();
            let state = if mode == 3 {
                before.clone()
            } else {
                before
                    .prepare_transaction(&[TransactionSpec {
                        effects: &[config.reconfigure(extension(mode))],
                        ..Default::default()
                    }])
                    .unwrap()
                    .apply()
                    .unwrap()
                    .state
            };
            let marks = active_line_decorations(&state, |head| {
                assert_ne!(mode & 1, 0, "uninstalled projection queried layout");
                if use_block
                    && let Some([from, to]) = block
                    && (from..=to).contains(&head)
                {
                    return Some(from);
                }
                state.text().line_at(head).map(|line| line.range.start)
            })
            .unwrap();
            let lines = marks
                .iter(0)
                .map(|range| {
                    let DecorationKind::Line(mark) = range.value.kind() else {
                        panic!("expected a line mark")
                    };
                    json!([range.from, range.to, mark.class()])
                })
                .collect::<Vec<_>>();
            let gutters = active_line_gutter_markers(&state).unwrap();
            let gutters = gutters
                .iter(0)
                .map(|range| {
                    assert!(range.value.content.is_none());
                    json!([range.from, range.to, range.value.element_class])
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(lines), step["lines"], "{name}: mode {mode}");
            assert_eq!(json!(gutters), step["gutters"], "{name}: mode {mode}");
        }
    }
}

#[test]
fn missing_or_invalid_layout_does_not_fall_back_to_a_stored_line() {
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd83d, 0xde00]),
        EditorSelection::single(1, 1),
        extension(3),
    )
    .unwrap();
    assert_eq!(
        active_line_decorations(&state, |_| None)
            .unwrap()
            .iter(0)
            .count(),
        0
    );
    assert!(matches!(
        active_line_decorations(&state, |_| Some(2)),
        Err(EditError::InvalidRange)
    ));
    assert_eq!(
        active_line_gutter_markers(&state).unwrap().iter(0).count(),
        1
    );
}
