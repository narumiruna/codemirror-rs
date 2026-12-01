use std::sync::Arc;

use codemirror_rs::{
    EditorState, Text,
    language::{
        fold::foldable_in_state,
        json::JsonDocument,
        lezer::{FOLD, LrFoldCallback},
    },
    language_data::json_language,
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

#[test]
fn json_fold_queries_match_the_pinned_inside_out_walk() {
    let language = json_language();
    let equivalent_fold: LrFoldCallback = Arc::new(|node, _| node.fold_inside());
    let fold_prop =
        FOLD.add(move |node| (node.name() == "Array").then(|| Some(equivalent_fold.clone())));
    let configured = language.with_node_props(&[fold_prop]);
    for line in include_str!("fixtures/json_fold_query.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let source = case["source"].as_str().unwrap();
        let name = case["name"].as_str().unwrap();
        let standalone = JsonDocument::parse(Text::new(source));
        let stock = EditorState::with_extensions(source, language.extension()).unwrap();
        let configured = EditorState::with_extensions(source, configured.extension()).unwrap();
        let view = EditorView::<()>::new(
            EditorState::with_extensions(source, language.viewport_extension().unwrap()).unwrap(),
        );
        assert!(view.json_syntax_tree(source.len()).unwrap().complete);
        for query in case["queries"].as_array().unwrap() {
            let [start, end]: [usize; 2] = serde_json::from_value(query[1].clone()).unwrap();
            let as_pair = |r: std::ops::Range<usize>| [r.start, r.end];
            assert_eq!(
                json!([
                    standalone.foldable(start, end).map(as_pair),
                    foldable_in_state(&stock, start, end).map(as_pair),
                    foldable_in_state(&configured, start, end).map(as_pair),
                    foldable_in_state(view.state(), start, end).map(as_pair),
                ]),
                Value::Array(vec![query[2].clone(); 4]),
                "{name}: {} (standalone, stock, configured, published)",
                query[0],
            );
        }
    }
}
