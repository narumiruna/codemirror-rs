use codemirror_rs::{
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
    },
    view::utf16::{EndScrollPadding, scroll_past_end},
};
use serde_json::Value;

fn state(doc: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

#[test]
fn pinned_padding_follows_installation_and_measurement_without_editing_text() {
    let slot = Compartment::new();
    let input = Text::from_lines(&[&[97, 0xd83d, 0xde00], &[946], &[108, 97, 115, 116]]).unwrap();
    let mut state = state(&input, slot.of(scroll_past_end()));
    let mut padding = EndScrollPadding::default();
    for line in include_str!("fixtures/view_scroll_past_end.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        let ext = match step {
            "retained install" => Some(Extension::group([scroll_past_end(), scroll_past_end()])),
            "unobserved removal" | "observed removal" => Some(Extension::default()),
            "reinstalled too short" | "reinstalled after read" => Some(scroll_past_end()),
            _ => None,
        };
        if let Some(ext) = ext {
            state = state
                .prepare_transaction(&[TransactionSpec {
                    effects: &[slot.reconfigure(ext)],
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
        }
        assert_eq!(state.text(), &input);
        let pinned = row["source"].as_str().unwrap().replace("\r\n", "\n");
        assert_eq!(
            state.text().to_units(),
            pinned.encode_utf16().collect::<Vec<_>>()
        );
        if row["read"].as_bool().unwrap() {
            let result = padding.update(
                &state,
                row["height"].as_f64().unwrap(),
                row["lineHeight"].as_f64().unwrap(),
                row["topPadding"].as_f64().unwrap(),
            );
            assert_eq!(result, row["bottomPadding"].as_f64(), "{step}");
        }
    }
}

#[test]
fn hosts_keep_measurements_separate_and_do_not_project_content_units() {
    let text = Text::from_lines(&[&[0xd800, 13, 10], &[], &[0xdc00]]).unwrap();
    let state = state(&text, scroll_past_end());
    let mut a = EndScrollPadding::default();
    let mut b = EndScrollPadding::default();
    assert_eq!(a.update(&state, 150.0, 20.0, 3.0), Some(126.5));
    assert_eq!(b.update(&state, 0.0, 20.0, 3.0), Some(1000.0));
    assert_eq!(a.update(&state, f64::NAN, 20.0, 3.0), Some(126.5));
    assert_eq!(b.update(&state, 23.5, 20.0, 3.0), Some(0.0));
    assert_eq!(state.text().to_units(), [0xd800, 13, 10, 10, 10, 0xdc00]);
    assert_eq!(state.text().line_count(), 3);
}
