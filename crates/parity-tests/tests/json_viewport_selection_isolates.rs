use std::time::Duration;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, RangeValue, SelectionRange,
    language::{
        BidiIsolateOptions,
        json::viewport_bidi_isolate_marks,
        lezer::{ISOLATE, Isolation},
    },
    language_data::json_language,
    setup::basic_setup,
    view::{
        EditorView, LrViewportExt, Viewport,
        bidi::Direction,
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
    },
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/json_viewport_selection_isolates.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn setup_expands_selection_from_published_json_without_supplied_visual_syntax() {
    for row in rows().filter(|row| row.get("updates").is_some()) {
        let name = row["name"].as_str().unwrap();
        let raw = row["source"].as_str().unwrap();
        let viewport = row["complete"] == false;
        let json = json_language();
        for staged in [false, true]
            .into_iter()
            .filter(|&staged| staged || !viewport)
        {
            let attachment = if staged {
                json.viewport_extension().unwrap()
            } else {
                json.extension()
            };
            let mut state = EditorState::with_extensions(
                raw,
                Extension::group([attachment, ALLOW_MULTIPLE_SELECTIONS.of(true)]),
            )
            .unwrap();
            let (spans, main): (Vec<(usize, usize, bool)>, usize) =
                serde_json::from_value(row["start"].clone()).unwrap();
            let selection = EditorSelection::new(
                spans
                    .into_iter()
                    .map(|(a, b, _)| SelectionRange::new(a, b))
                    .collect(),
                main,
            )
            .unwrap();
            state.set_selection(selection).unwrap();
            let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
            if staged {
                let output = setup.view().json_syntax_tree(0).unwrap();
                assert_eq!(json!(output.complete), row["complete"], "{name}");
            }
            for wanted in row["updates"].as_array().unwrap() {
                let previous = setup.view().state().selection().clone();
                setup
                    .key_event_with(
                        KeyEvent::new(
                            "i",
                            KeyModifiers {
                                control: true,
                                ..KeyModifiers::default()
                            },
                        ),
                        Duration::ZERO,
                        (),
                        Default::default(),
                    )
                    .unwrap();
                let selection = setup.view().state().selection();
                let ranges: Vec<_> = selection
                    .ranges()
                    .iter()
                    .map(|r| json!([r.anchor(), r.head(), r.undirectional()]))
                    .collect();
                assert_eq!(
                    json!([previous != *selection, [ranges, selection.main_index()]]),
                    *wanted,
                    "{name}, viewport={staged}"
                );
            }
            assert_eq!(setup.view().state().text().as_str(), raw);
            assert_eq!(setup.view().undo_depth(), 0);
        }
    }
}

#[test]
fn published_json_isolation_matches_the_pinned_nodes_and_directions() {
    for row in rows().filter(|row| row.get("visible").is_some()) {
        let name = row["name"].as_str().unwrap();
        let mut language = json_language().clone();
        if row["configured"] == true {
            language = language.with_node_props(&[ISOLATE.add(|node| match node.name() {
                "PropertyName" => Some(Some(Isolation::Rtl)),
                "String" => Some(Some(Isolation::Ltr)),
                _ => None,
            })]);
        }
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            language.viewport_extension().unwrap(),
        )
        .unwrap();
        let visible: Vec<[usize; 2]> = serde_json::from_value(row["visible"].clone()).unwrap();
        let viewport =
            Viewport::around(state.text(), visible.into_iter().map(|[a, b]| a..b)).unwrap();
        let options = BidiIsolateOptions {
            always_isolate: row["always"] == true,
            text_direction: if row["direction"] == 0 {
                Direction::Ltr
            } else {
                Direction::Rtl
            },
            ..BidiIsolateOptions::default()
        };
        assert!(
            viewport_bidi_isolate_marks(&state, &viewport, options)
                .unwrap()
                .is_empty()
        );
        let view = EditorView::<()>::new(state);
        let result = viewport_bidi_isolate_marks(view.state(), &viewport, options).unwrap();
        let marks: Vec<_> = result
            .iter(0)
            .map(|mark| {
                assert_eq!(mark.value.class(), "cm-iso");
                assert!(mark.value.start_side() < 0 && mark.value.end_side() > 0);
                let direction = match mark.value.bidi_direction() {
                    None => "auto",
                    Some(Direction::Ltr) => "ltr",
                    Some(Direction::Rtl) => "rtl",
                };
                json!([mark.from, mark.to, direction])
            })
            .collect();
        assert_eq!(json!(marks), row["ranges"], "{name}");
    }
}

#[test]
fn unpublished_and_token_overrun_regions_do_not_supply_isolates() {
    let source = format!("[\"אב\",\"{}\",0]", "猫".repeat(3200));
    let state =
        EditorState::with_extensions(&source, json_language().viewport_extension().unwrap())
            .unwrap();
    let mut view = EditorView::<()>::new(state);
    let viewport = Viewport::complete(view.state().text());
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..BidiIsolateOptions::default()
    };
    let output = view.json_syntax_tree(0).unwrap();
    assert!(!output.complete);
    assert!(output.tree.root().range().end > output.parsed_to);
    let ends = |view: &EditorView<()>| {
        viewport_bidi_isolate_marks(view.state(), &viewport, options)
            .unwrap()
            .iter(0)
            .map(|mark| mark.to)
            .collect::<Vec<_>>()
    };
    assert_eq!(ends(&view), [7]);
    assert!(
        view.ensure_json_syntax_tree(source.len(), 4096)
            .unwrap()
            .unwrap()
            .complete
    );
    assert_eq!(ends(&view), [7]);
    assert!(view.force_json_parsing(source.len(), 0).unwrap());
    assert_eq!(ends(&view), [7, source.len() - 3]);
}
