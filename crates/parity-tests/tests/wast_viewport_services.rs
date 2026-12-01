use std::sync::Arc;

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    autocomplete::brackets::{close_brackets, insert_bracket},
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        wast::{CLOSED_BY, FOLD, OPENED_BY, WastFoldCallback},
    },
    language_data::wast_language,
    view::{EditorView, WastViewportExt},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn wast_editor_services_match_the_published_tree() {
    let fold: WastFoldCallback = Arc::new(|node, state| {
        let range = node.range();
        assert!(state.text().is_valid_range(range.clone()));
        Some(range.start + 2..range.end - 1)
    });
    let custom = wast_language().with_node_props(&[
        CLOSED_BY.add(|row| row.is("Keyword").then(|| vec!["Number".into()])),
        OPENED_BY.add(|row| row.is("Number").then(|| vec!["Keyword".into()])),
        FOLD.add(move |row| row.is("App").then(|| Some(fold.clone()))),
    ]);
    for line in include_str!("fixtures/wast_viewport_services.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let language = if row["custom"] == true {
            &custom
        } else {
            wast_language()
        };
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.to_owned()));
        let state = EditorState::with_extensions(
            source,
            Extension::group([
                language.viewport_extension().unwrap(),
                policy,
                close_brackets(),
                bracket_matching(BracketMatchingOptions {
                    brackets: Some(Arc::from("()")),
                    ..Default::default()
                }),
            ]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        assert!(view.wast_syntax_tree(source.len()).unwrap().complete);
        for record in row["folds"].as_array().unwrap() {
            let start = byte(&record[0]);
            let end = byte(&record[1]);
            let actual = foldable_in_state(view.state(), start, end).map(|r| [r.start, r.end]);
            assert_eq!(json!(actual), record[2], "{name} fold at {start}");
        }
        for probe in row["brackets"].as_array().unwrap() {
            let at = byte(&probe[0]);
            view.set_selection(EditorSelection::single(at, at)).unwrap();
            let hits = state_bracket_matches(view.state()).unwrap();
            assert!(hits.len() <= 1);
            let hit = hits.first().map(|m| {
                json!([
                    [m.start.start, m.start.end],
                    m.end.as_ref().map(|r| [r.start, r.end]),
                    m.matched
                ])
            });
            assert_eq!(json!(hit), probe[1], "{name} bracket at {at}");
        }
        for probe in row["quotes"].as_array().unwrap() {
            let at = byte(&probe[0]);
            view.set_selection(EditorSelection::single(at, at)).unwrap();
            let proposal = insert_bracket(view.state(), "\"").unwrap();
            let edits = proposal.as_ref().map(|tx| {
                tx.changes()
                    .changes()
                    .map(|(r, s)| json!([r.start, r.end, s]))
                    .collect::<Vec<_>>()
            });
            let delta = proposal
                .as_ref()
                .and_then(|tx| tx.selection())
                .map(|s| s.main().head() - at);
            assert_eq!(json!(edits), probe[1], "{name} quote at {at}");
            assert_eq!(json!(delta), probe[2], "{name} quote selection at {at}");
        }
    }
}

#[test]
fn staged_wast_does_not_supply_folds_or_quote_syntax() {
    let source = format!(
        "(module\n{}  (func\n    (data \"tail\"))\n)",
        "  (nop)\n".repeat(1_000)
    );
    let state = EditorState::with_extensions(
        &source,
        Extension::group([
            wast_language().viewport_extension().unwrap(),
            close_brackets(),
        ]),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let start = source.rfind("  (func").unwrap();
    let end = start + "  (func".len();
    let at = source.find('"').unwrap();
    view.set_selection(EditorSelection::single(at, at)).unwrap();
    assert!(foldable_in_state(view.state(), 0, "(module".len()).is_none());
    assert!(
        view.ensure_wast_syntax_tree(source.len(), 40_000)
            .unwrap()
            .unwrap()
            .complete
    );
    assert!(foldable_in_state(view.state(), start, end).is_none());
    assert!(insert_bracket(view.state(), "\"").unwrap().is_none());
    assert!(view.force_wast_parsing(source.len(), 0).unwrap());
    assert!(foldable_in_state(view.state(), start, end).is_some());
    assert!(insert_bracket(view.state(), "\"").unwrap().is_some());
}
