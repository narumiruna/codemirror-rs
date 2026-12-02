use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR,
    language::{
        fold::foldable_in_state,
        lezer::{FOLD, LrFoldCallback, LrStateExt},
    },
    language_data::json_language,
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

#[test]
fn unfinished_json_fold_uses_logical_utf16_distance_from_the_published_tree_end() {
    for row in include_str!("fixtures/json_viewport_fold_frontier.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let separator = row["separator"].as_str();
        let padding: usize = serde_json::from_value(row["padding"].clone()).unwrap();
        let fill: usize = serde_json::from_value(row["fill"].clone()).unwrap();
        let tail = row["tail"].as_str().unwrap();
        let opener = "\n  {\"💡\":\n  [\n    1".replace('\n', separator.unwrap_or("\n"));
        let source = format!(
            "[{}{opener}{tail}\"🌿{}\",{}1]",
            " ".repeat(padding),
            "a".repeat(fill),
            "0,".repeat(100)
        );
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut language = json_language().clone();
        let configured = row["configured"].as_bool().unwrap();
        if configured {
            let recorded = calls.clone();
            let callback: LrFoldCallback = Arc::new(move |node, _| {
                let range = node.range();
                recorded.lock().unwrap().push([range.start, range.end]);
                node.fold_inside()
            });
            language = language.with_node_props(&[
                FOLD.add(move |row| row.is("Array").then(|| Some(callback.clone())))
            ]);
        }
        let policy = separator.map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()));
        let extensions = Extension::group([policy, language.viewport_extension().unwrap()]);
        let state = if separator.is_some() {
            EditorState::create(source, None, extensions).unwrap()
        } else {
            EditorState::with_extensions(source, extensions).unwrap()
        };
        let end = state.text().len();
        let mut view = EditorView::<()>::new(state);
        let retained = view.state().clone();
        let check = |state: &EditorState, phase: &str| {
            let context = format!("{name} ({phase}, configured={configured})");
            let expected = &row[phase];
            let published = state.json_syntax_tree(0).unwrap();
            assert_eq!(published.complete, phase == "complete", "{context}");
            assert_eq!(
                json!(published.tree.root().range().end),
                expected["rootEnd"],
                "{context}"
            );
            let line = state.text().line(3).unwrap().range;
            assert_eq!(json!([line.start, line.end]), row["line"], "{context}");
            let fold = foldable_in_state(state, line.start, line.end).map(|r| [r.start, r.end]);
            assert_eq!(json!(fold), expected["fold"], "{context}");
            assert_eq!(
                json!(std::mem::take(&mut *calls.lock().unwrap())),
                expected["calls"],
                "{context}"
            );
        };
        check(&retained, "partial");
        assert!(view.force_json_parsing(end, 10_000).unwrap(), "{name}");
        check(view.state(), "complete");
        check(&retained, "partial");
    }
}
