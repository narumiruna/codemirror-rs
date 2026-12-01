use std::sync::Arc;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, Change, ChangeSet, EditError, EditorSelection, EditorState,
    Extension, Precedence, SelectionRange, Text, Transaction,
    view::{
        PointerClick, PointerHit, PointerSelection, click_adds_selection_range,
        keymap::{KeyModifiers, KeyPlatform},
        selection_layers::{
            RectangleHit, RectangleStartEvent, RectangularSelection, rectangular_selection,
        },
    },
    word_characters,
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn side(value: &Value) -> Assoc {
    match value.as_i64().unwrap() {
        -1 => Assoc::Before,
        1 => Assoc::After,
        other => panic!("unexpected hit association {other}"),
    }
}

fn describe(selection: &EditorSelection) -> Value {
    json!(
        selection
            .ranges()
            .iter()
            .map(|range| {
                let assoc = match range.assoc() {
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                    None => 0,
                };
                json!([range.anchor(), range.head(), assoc, range.undirectional()])
            })
            .collect::<Vec<_>>()
    )
}

#[test]
fn pointer_transactions_match_pinned_browser_with_scripted_hits() {
    for line in include_str!("fixtures/view_pointer_selection.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["rectangle"] == true {
            continue;
        }
        let atoms = row["atoms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| number(&r[0])..number(&r[1]))
            .collect::<Vec<_>>();
        let initial = row["initial"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| SelectionRange::new(number(&r[0]), number(&r[1])))
            .collect();
        let mut extensions =
            vec![ALLOW_MULTIPLE_SELECTIONS.of(row["multiple"].as_bool().unwrap_or(true))];
        if let Some(extra) = row["wordChars"].as_str() {
            let extra = Arc::<str>::from(extra);
            extensions.push(word_characters(move |_, _| Some(extra.clone())));
        }
        if row["policy"] == true {
            extensions.extend([
                click_adds_selection_range(|_, click| click.modifiers.alt)
                    .with_precedence(Precedence::High),
                click_adds_selection_range(|_, _| true),
            ]);
        }
        let mut state = EditorState::create_from_text(
            Text::new(row["source"].as_str().unwrap()),
            Some(EditorSelection::new(initial, number(&row["main"])).unwrap()),
            Extension::group(extensions),
        )
        .unwrap();
        let mut drag = None;
        for (step, expected) in row["steps"].as_array().unwrap().iter().enumerate() {
            let action = &expected["action"];
            let name = row["name"].as_str().unwrap();
            match action["type"].as_str().unwrap() {
                "edit" => {
                    let c = &action["change"];
                    let changes = ChangeSet::single(Change::new(
                        number(&c[0])..number(&c[1]),
                        c[2].as_str().unwrap(),
                    ))
                    .unwrap();
                    let desc = changes.desc(state.text().len()).unwrap();
                    state.update(Transaction::new(changes)).unwrap();
                    if let Some(drag) = drag.as_mut() {
                        PointerSelection::map(drag, &desc).unwrap();
                    }
                }
                event => {
                    let hit = PointerHit {
                        position: number(&action["at"]),
                        side: side(&action["assoc"]),
                    };
                    if event == "mousedown" {
                        let options = &action["options"];
                        drag = PointerSelection::start(
                            &state,
                            PointerClick {
                                button: 0,
                                detail: number(&action["detail"]),
                                modifiers: KeyModifiers {
                                    shift: options["shift"] == true,
                                    alt: options["alt"] == true,
                                    control: options["control"] == true,
                                    ..Default::default()
                                },
                                platform: KeyPlatform::Linux,
                            },
                            hit,
                        )
                        .unwrap();
                    }
                    let transaction = drag
                        .as_ref()
                        .unwrap()
                        .transaction(&state, hit, |_| None, &atoms, false)
                        .unwrap();
                    assert_eq!(
                        json!(transaction.is_some()),
                        expected["fired"],
                        "{name} step {step}"
                    );
                    if let Some(transaction) = transaction {
                        assert!(transaction.is_user_event("select.pointer"));
                        assert!(
                            !transaction.scroll_into_view() && transaction.changes().is_empty()
                        );
                        state.update(transaction).unwrap();
                    }
                }
            }
            assert_eq!(state.text().as_str(), expected["doc"].as_str().unwrap());
            assert_eq!(
                json!(state.selection().main_index()),
                expected["main"],
                "{name} step {step}"
            );
            assert_eq!(
                describe(state.selection()),
                expected["selection"],
                "{name} step {step}"
            );
        }
    }
}

#[test]
fn rectangle_columns_match_pinned_clusters_and_tab_stops() {
    let fixture: Value = include_str!("fixtures/view_pointer_selection.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap())
        .find(|row| row["rectangle"] == true)
        .unwrap();
    let mut state = EditorState::with_extensions(
        fixture["source"].as_str().unwrap(),
        rectangular_selection(Default::default()),
    )
    .unwrap();
    let mut drag = None;
    for (index, step) in fixture["steps"].as_array().unwrap().iter().enumerate() {
        let action = &step["action"];
        let hit = RectangleHit {
            position: number(&action["at"]),
            line_end_column: None,
        };
        if action["type"] == "mousedown" {
            let event = RectangleStartEvent {
                button: 0,
                modifiers: KeyModifiers {
                    alt: true,
                    ..KeyModifiers::default()
                },
            };
            drag = RectangularSelection::start(&state, event, hit).unwrap();
        }
        let selection = drag
            .as_ref()
            .unwrap()
            .selection(&state, Some(hit), false)
            .unwrap();
        assert_eq!(
            describe(&selection),
            step["selection"],
            "rectangle step {index}"
        );
        if step["fired"] == true {
            state
                .update(Transaction::default().with_selection(selection))
                .unwrap();
        }
    }
}

#[test]
fn pointer_validates_native_boundaries_and_accepts_host_line_blocks() {
    let state = EditorState::new("😀\r\nsecond\r\nlast");
    let click = PointerClick {
        button: 0,
        detail: 3,
        modifiers: KeyModifiers::default(),
        platform: KeyPlatform::Linux,
    };
    let hit = |position| PointerHit {
        position,
        side: Assoc::After,
    };
    assert!(matches!(
        PointerSelection::start(&state, click, hit(5)),
        Err(EditError::InvalidRange)
    ));
    assert!(matches!(
        PointerSelection::start(&state, click, hit(1)),
        Err(EditError::InvalidRange)
    ));
    let pointer = PointerSelection::start(&state, click, hit(6))
        .unwrap()
        .unwrap();
    assert!(matches!(
        pointer.transaction(&state, hit(6), |_| Some(1..12), &[], false),
        Err(EditError::InvalidRange)
    ));
    assert!(matches!(
        pointer.transaction(&state, hit(6), |_| None, &[0..5, 6..8], false),
        Err(EditError::InvalidRange)
    ));
    let selected = pointer
        .transaction(&state, hit(6), |_| Some(0..12), &[], false)
        .unwrap()
        .unwrap();
    assert_eq!(selected.selection().unwrap().main().range(), 0..14);
}
