use codemirror_rs::{
    EditorState, Text,
    language::{fold::foldable_in_state, lezer_grammar::LezerDocument},
    language_data::lezer_language,
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

#[test]
fn lezer_fold_queries_follow_the_pinned_inside_out_walk() {
    let language = lezer_language();
    for row in include_str!("fixtures/lezer_fold_query.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let source = row["source"].as_str().unwrap();
        let doc = LezerDocument::parse(Text::new(source));
        let attached = EditorState::with_extensions(source, language.extension()).unwrap();
        let view = EditorView::<()>::new(
            EditorState::with_extensions(source, language.viewport_extension().unwrap()).unwrap(),
        );
        assert!(view.lezer_syntax_tree(source.len()).unwrap().complete);
        for query in row["queries"].as_array().unwrap() {
            let [start, end]: [usize; 2] = serde_json::from_value(query[0].clone()).unwrap();
            let pair = |range: std::ops::Range<usize>| [range.start, range.end];
            assert_eq!(
                json!([
                    doc.foldable(start, end).map(pair),
                    foldable_in_state(&attached, start, end).map(pair),
                    foldable_in_state(view.state(), start, end).map(pair),
                ]),
                Value::Array(vec![query[1].clone(); 3]),
                "{} {start}..{end} (direct, attached, published)",
                row["name"],
            );
        }
    }
}
