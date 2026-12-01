use std::sync::Arc;

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    autocomplete::brackets::{close_brackets, insert_bracket},
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
    },
    language_data::json_language,
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn fold_and_bracket_services_follow_the_published_json_snapshot() {
    for line in include_str!("fixtures/json_viewport_services.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let raw = row["raw"].as_str().unwrap();
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.to_owned()));
        let config = &row["config"];
        let brackets = bracket_matching(BracketMatchingOptions {
            brackets: Some(Arc::from(config["brackets"].as_str().unwrap())),
            max_scan_distance: Some(byte(&config["maxScanDistance"])),
            after_cursor: config["afterCursor"].as_bool(),
            ..BracketMatchingOptions::default()
        });
        let state = EditorState::with_extensions(
            raw,
            Extension::group([
                policy,
                brackets,
                close_brackets(),
                json_language().viewport_extension().unwrap(),
            ]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        for (i, capture) in row["captures"].as_array().unwrap().iter().enumerate() {
            if i > 0 {
                let staged = view
                    .ensure_json_syntax_tree(raw.len(), 200_000)
                    .unwrap()
                    .unwrap();
                assert!(staged.complete);
                assert!(view.json_syntax_tree(raw.len()).is_none());
                let [first, ..] = capture["folds"].as_array().unwrap().as_slice() else {
                    panic!()
                };
                assert_eq!(
                    foldable_in_state(view.state(), byte(&first[0]), byte(&first[1])),
                    None
                );
                assert!(view.force_json_parsing(raw.len(), 0).unwrap());
            }
            let published = view.json_syntax_tree(0).unwrap();
            assert_eq!(json!(published.complete), capture["complete"], "{name}");
            assert_eq!(
                json!(published.tree.root().range().end),
                capture["rootEnd"],
                "{name}"
            );
            for fold in capture["folds"].as_array().unwrap() {
                let start = byte(&fold[0]);
                let end = byte(&fold[1]);
                let actual = foldable_in_state(view.state(), start, end).map(|r| [r.start, r.end]);
                assert_eq!(json!(actual), fold[2], "{name}: fold {start}..{end}");
            }
            for probe in capture["probes"].as_array().unwrap() {
                let at = byte(&probe[0]);
                view.set_selection(EditorSelection::single(at, at)).unwrap();
                let shown = state_bracket_matches(view.state()).unwrap();
                assert!(shown.len() <= 1);
                let actual = shown.first().map(|m| {
                    json!([
                        [m.start.start, m.start.end],
                        m.end.as_ref().map(|r| [r.start, r.end]),
                        m.matched
                    ])
                });
                assert_eq!(json!(actual), probe[1], "{name}: bracket near {at}");
            }
            for probe in capture["quotes"].as_array().unwrap() {
                let at = byte(&probe[0]);
                view.set_selection(EditorSelection::single(at, at)).unwrap();
                let actual = insert_bracket(view.state(), "\"")
                    .unwrap()
                    .map(|transaction| {
                        let changes: Vec<_> = transaction
                            .changes()
                            .changes()
                            .map(|(r, insert)| json!([r.start, r.end, insert]))
                            .collect();
                        let head = transaction.selection().map_or(at, |s| s.main().head());
                        json!([changes, head - at])
                    });
                assert_eq!(json!(actual), probe[1], "{name}: quote near {at}");
            }
        }
        assert_eq!(view.state().text().as_str(), raw);
    }
}
