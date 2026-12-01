use std::time::Duration;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, RangeValue,
    language::{
        BidiIsolateOptions,
        wast::{
            CLOSED_BY, ISOLATE, WastIsolation, select_wast_parent_syntax,
            viewport_bidi_isolate_marks, viewport_bracket_gap,
        },
    },
    language_data::{WastLanguage, wast_language},
    setup::basic_setup,
    view::{
        EditorView, Viewport, WastViewportExt,
        bidi::Direction,
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
    },
};
use serde_json::{Value, json};

fn byte(v: &Value) -> usize {
    usize::try_from(v.as_u64().unwrap()).unwrap()
}

fn rows(kind: &str) -> impl Iterator<Item = Value> + '_ {
    include_str!("fixtures/wast_viewport_actions.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .filter(move |row| row["kind"] == kind)
}

#[test]
fn mod_i_expands_wast_nodes_in_order() {
    for row in rows("select") {
        let source = row["source"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        let lang = wast_language();
        for extension in [lang.extension(), lang.viewport_extension().unwrap()] {
            let mut state = EditorState::with_extensions(
                source,
                Extension::group([extension, ALLOW_MULTIPLE_SELECTIONS.of(true)]),
            )
            .unwrap();
            let ranges: Vec<_> = row["heads"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| EditorSelection::cursor(byte(v), None, None, None))
                .collect();
            let main = ranges.len() - 1;
            state
                .set_selection(EditorSelection::new(ranges, main).unwrap())
                .unwrap();
            let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
            for expected in row["steps"].as_array().unwrap() {
                let before = editor.view().state().selection().clone();
                editor
                    .key_event_with(
                        KeyEvent::new(
                            "i",
                            KeyModifiers {
                                control: true,
                                ..Default::default()
                            },
                        ),
                        Duration::ZERO,
                        (),
                        Default::default(),
                    )
                    .unwrap();
                let after = editor.view().state().selection();
                let ranges: Vec<_> = after
                    .ranges()
                    .iter()
                    .map(|r| json!([r.range().start, r.range().end, r.undirectional()]))
                    .collect();
                assert_eq!(
                    json!([&before != after, ranges, after.main_index()]),
                    *expected,
                    "{name}"
                );
            }
            assert_eq!(editor.view().state().text().as_str(), source);
            assert_eq!(editor.view().undo_depth(), 0);
        }
    }
}

fn language(config: &str) -> WastLanguage {
    match config {
        "stock" => wast_language().clone(),
        "empty" => {
            wast_language().with_node_props(&[CLOSED_BY.add(|row| row.is("(").then(Vec::new))])
        }
        "keyword" => wast_language().with_node_props(&[
            CLOSED_BY.add(|row| row.is("Keyword").then(|| vec!["Number".into()]))
        ]),
        _ => panic!("unknown row"),
    }
}

#[test]
fn wast_enter_uses_current_configured_roles() {
    for row in rows("enter") {
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let lang = language(row["config"].as_str().unwrap());
        for extension in [lang.extension(), lang.viewport_extension().unwrap()] {
            let mut state = EditorState::with_extensions(source, extension).unwrap();
            let at = byte(&row["at"]);
            state
                .set_selection(EditorSelection::single(at, at))
                .unwrap();
            let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
            assert!(
                editor
                    .key_event_with(
                        KeyEvent::new("Enter", Default::default()),
                        Duration::ZERO,
                        (),
                        Default::default()
                    )
                    .unwrap()
                    .key
                    .handled
            );
            assert_eq!(editor.view().state().text().as_str(), row["next"], "{name}");
            assert_eq!(
                editor.view().state().selection().main().head(),
                byte(&row["head"]),
                "{name}"
            );
            assert_eq!(editor.view().undo_depth(), 1);
            editor.view_mut().undo().unwrap();
            assert_eq!(editor.view().state().text().as_str(), source);
        }
    }
}

#[test]
fn wast_viewport_isolation_reads_configured_rows() {
    for row in rows("iso") {
        let mut lang = wast_language().clone();
        if row["custom"] == true {
            lang = lang.with_node_props(&[ISOLATE.add(|row| match row.name() {
                "LineComment" => Some(None),
                "BlockComment" => Some(Some(WastIsolation::Ltr)),
                "String" => Some(Some(WastIsolation::Rtl)),
                _ => None,
            })]);
        }
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            lang.viewport_extension().unwrap(),
        )
        .unwrap();
        let view = EditorView::<()>::new(state);
        let visible: Vec<[usize; 2]> = serde_json::from_value(row["visible"].clone()).unwrap();
        let viewport =
            Viewport::around(view.state().text(), visible.into_iter().map(|[a, b]| a..b)).unwrap();
        let options = BidiIsolateOptions {
            always_isolate: row["always"] == true,
            ..Default::default()
        };
        let marks = viewport_bidi_isolate_marks(view.state(), &viewport, options).unwrap();
        let actual: Vec<_> = marks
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
        assert_eq!(json!(actual), row["ranges"], "{}", row["name"]);
    }
}

#[test]
fn an_overrun_string_needs_publication_for_enter_selection_and_isolation() {
    let source = format!("(data   \"{}\")", "אב".repeat(2_200));
    let start = source.find('"').unwrap();
    let token = start..source.rfind('"').unwrap() + 1;
    let language = wast_language()
        .with_node_props(&[CLOSED_BY.add(|row| row.is("Keyword").then(|| vec!["String".into()]))]);
    let mut state =
        EditorState::with_extensions(&source, language.viewport_extension().unwrap()).unwrap();
    let caret = start + 3;
    state
        .set_selection(EditorSelection::single(caret, caret))
        .unwrap();
    let mut view = EditorView::<()>::new(state);
    let viewport = Viewport::complete(view.state().text());
    let options = BidiIsolateOptions {
        always_isolate: true,
        ..Default::default()
    };
    let initial = view.wast_syntax_tree(0).unwrap();
    assert!(initial.tree.root().range().end > initial.parsed_to);
    for stage in [false, true] {
        if stage {
            assert!(
                view.ensure_wast_syntax_tree(source.len(), 20_000)
                    .unwrap()
                    .unwrap()
                    .complete
            );
        }
        assert!(viewport_bracket_gap(view.state(), 6).is_none());
        assert!(
            select_wast_parent_syntax(view.state(), None)
                .unwrap()
                .is_none()
        );
        assert!(
            viewport_bidi_isolate_marks(view.state(), &viewport, options)
                .unwrap()
                .is_empty()
        );
    }
    assert!(view.force_wast_parsing(source.len(), 0).unwrap());
    assert_eq!(viewport_bracket_gap(view.state(), 6), Some(5..start));
    let plan = select_wast_parent_syntax(view.state(), None)
        .unwrap()
        .unwrap();
    assert_eq!(plan.selection().unwrap().main().range(), token);
    let marks = viewport_bidi_isolate_marks(view.state(), &viewport, options).unwrap();
    assert_eq!(
        marks
            .iter(0)
            .map(|mark| mark.from..mark.to)
            .collect::<Vec<_>>(),
        [token]
    );
}
