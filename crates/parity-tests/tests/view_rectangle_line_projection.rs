use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Text,
    Transaction,
    view::{
        keymap::KeyModifiers,
        selection_layers::{
            RectangleHit, RectangleStartEvent, RectangularSelection, rectangular_selection,
        },
    },
};
use serde_json::{Value, json};

fn replay(name: &str, with_host_lines: bool) {
    let fixture = include_str!("fixtures/view_rectangle_line_projection.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let mut extensions = vec![
        ALLOW_MULTIPLE_SELECTIONS.of(true),
        rectangular_selection(Default::default()),
    ];
    let separator = if with_host_lines {
        // Override the state's line rules in the host without changing its bytes.
        Some("\n")
    } else {
        fixture["separator"].as_str()
    };
    if let Some(separator) = separator {
        extensions.push(LINE_SEPARATOR.of(separator.to_owned()));
    }
    let mut state = EditorState::create_from_text(
        Text::new(fixture["source"].as_str().unwrap()),
        None,
        Extension::group(extensions),
    )
    .unwrap();
    let mut drag: Option<RectangularSelection> = None;
    for (index, step) in fixture["steps"].as_array().unwrap().iter().enumerate() {
        let action = &step["action"];
        match action["type"].as_str().unwrap() {
            "prefix" => {
                let change =
                    ChangeSet::single(Change::new(0..0, action["text"].as_str().unwrap())).unwrap();
                let desc = change.desc(state.text().len()).unwrap();
                let previous = state.clone();
                state.update(Transaction::new(change)).unwrap();
                let drag = drag.as_mut().unwrap();
                if with_host_lines {
                    drag.update_with_lines(&host_lines(&previous), &host_lines(&state), &desc)
                        .unwrap();
                } else {
                    drag.update(&previous, &state, &desc).unwrap();
                }
            }
            event => {
                let hit = RectangleHit {
                    position: action["at"].as_u64().unwrap().try_into().unwrap(),
                    line_end_column: None,
                };
                if event == "mousedown" {
                    let event = RectangleStartEvent {
                        button: 0,
                        modifiers: KeyModifiers {
                            alt: true,
                            ..Default::default()
                        },
                    };
                    drag = if with_host_lines {
                        RectangularSelection::start_with_lines(
                            &state,
                            event,
                            hit,
                            &host_lines(&state),
                        )
                    } else {
                        RectangularSelection::start(&state, event, hit)
                    }
                    .unwrap();
                } else {
                    assert_eq!(event, "mousemove");
                }
                let drag = drag.as_ref().unwrap();
                let selection = if with_host_lines {
                    drag.selection_with_lines(&state, Some(hit), false, &host_lines(&state))
                } else {
                    drag.selection(&state, Some(hit), false)
                }
                .unwrap();
                state
                    .update(Transaction::default().with_selection(selection))
                    .unwrap();
            }
        }
        assert_eq!(state.text().as_str(), step["doc"].as_str().unwrap());
        let selection = state.selection();
        assert_eq!(
            json!(selection.main_index()),
            step["main"],
            "{name} step {index}"
        );
        let ranges = selection
            .ranges()
            .iter()
            .map(|r| [r.anchor(), r.head()])
            .collect::<Vec<_>>();
        assert_eq!(json!(ranges), step["ranges"], "{name} step {index}");
    }
}

fn host_lines(state: &EditorState) -> Text {
    codemirror_rs::line_projection::editor_lines(state.text().as_str())
        .unwrap_or_else(|| state.text().clone())
}

#[test]
fn lone_cr_and_crlf_each_end_a_rectangle_row() {
    replay("lone CR and CRLF delimit separate rectangle rows", false);
}

#[test]
fn start_line_maps_across_inserted_lone_cr_breaks() {
    replay("map the start line across inserted lone CR breaks", false);
}

#[test]
fn host_line_view_maps_even_when_the_state_separator_is_explicit() {
    replay("map the start line across inserted lone CR breaks", true);
}

#[test]
fn explicit_separator_keeps_lone_cr_inside_the_rectangle_row() {
    replay("an explicit LF keeps lone CR inside a rectangle row", false);
}
