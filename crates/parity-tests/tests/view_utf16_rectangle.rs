use codemirror_rs::{
    EditError,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionSpec,
        view::{
            keymap::KeyModifiers,
            selection_layers::{
                RectangleHit, RectangleStartEvent, RectangularSelection, rectangular_selection,
            },
        },
    },
};
use serde_json::{Value, json};

fn hit(position: usize) -> RectangleHit {
    RectangleHit {
        position,
        line_end_column: None,
    }
}

fn alt() -> RectangleStartEvent {
    RectangleStartEvent {
        modifiers: KeyModifiers {
            alt: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn offset(source: &str, value: &Value) -> usize {
    let byte = value.as_u64().unwrap() as usize;
    source[..byte].replace("\r\n", "\n").encode_utf16().count()
}

#[test]
fn viewport_hits_and_accepted_edits_match_the_pinned_rectangle_drag() {
    for line in include_str!("fixtures/view_rectangle_line_projection.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source: Vec<_> = row["source"].as_str().unwrap().encode_utf16().collect();
        let sep: Vec<_> = row["separator"]
            .as_str()
            .unwrap_or_default()
            .encode_utf16()
            .collect();
        let mut state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::new(&sep, true).into(),
                rectangular_selection(Default::default()),
            ]),
        )
        .unwrap();
        let mut drag: Option<RectangularSelection> = None;
        for (index, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let source = step["doc"].as_str().unwrap();
            let action = &step["action"];
            match action["type"].as_str().unwrap() {
                "prefix" => {
                    let units: Vec<_> = action["text"].as_str().unwrap().encode_utf16().collect();
                    let changes = ChangeSet::of(
                        state.text().len(),
                        [Change::new(0..0, state.to_text(&units).unwrap())],
                    )
                    .unwrap();
                    let next = state.update(&changes, None).unwrap().state;
                    drag.as_mut()
                        .unwrap()
                        .update(&state, &next, changes.desc())
                        .unwrap();
                    state = next;
                }
                event => {
                    let position = hit(offset(source, &action["at"]));
                    if event == "mousedown" {
                        drag = RectangularSelection::start(&state, alt(), position).unwrap();
                    }
                    let selection = drag
                        .as_ref()
                        .unwrap()
                        .selection(&state, Some(position), false)
                        .unwrap();
                    state = state
                        .prepare_transaction(&[TransactionSpec {
                            selection: Some(&selection),
                            ..Default::default()
                        }])
                        .unwrap()
                        .apply()
                        .unwrap()
                        .state;
                }
            }
            assert_eq!(
                state.text(),
                &state
                    .to_text(&source.encode_utf16().collect::<Vec<_>>())
                    .unwrap()
            );
            let actual = state
                .selection()
                .ranges()
                .iter()
                .map(|r| [r.anchor(), r.head()])
                .collect::<Vec<_>>();
            let expected = step["ranges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| [offset(source, &r[0]), offset(source, &r[1])])
                .collect::<Vec<_>>();
            assert_eq!(actual, expected, "{} step {index}", row["name"]);
            assert_eq!(
                json!(state.selection().main_index()),
                step["main"],
                "{} step {index}",
                row["name"]
            );
        }
    }
}

#[test]
fn fallback_uses_exact_offsets_and_preserves_initial_selection() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00], &[0xdc00, 13, 10, 65]]).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(6, 6),
        rectangular_selection(Default::default()),
    )
    .unwrap();
    assert!(
        RectangularSelection::start(&state, RectangleStartEvent::default(), hit(1))
            .unwrap()
            .is_none()
    );
    let drag = RectangularSelection::start(&state, alt(), hit(2))
        .unwrap()
        .unwrap();
    let result = drag.selection(&state, Some(hit(1)), true).unwrap();
    let spans = result
        .ranges()
        .iter()
        .map(|r| (r.anchor(), r.head()))
        .collect::<Vec<_>>();
    assert_eq!(spans, [(1, 4), (6, 6)]);
    assert_eq!(result.main_index(), 0);
    assert_eq!(
        drag.selection(&state, None, true).unwrap(),
        *state.selection()
    );
    assert_eq!(
        drag.selection(&state, Some(hit(doc.len())), false),
        Err(EditError::InvalidSelection)
    );
}
