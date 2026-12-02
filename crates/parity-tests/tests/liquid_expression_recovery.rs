use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Text, Transaction,
    autocomplete::session::CompletionItem,
    language::liquid::LiquidDocument,
    language_data::{LiquidSupportConfig, ScriptCompletionSource, liquid_configured},
};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn assert_tree(doc: &LiquidDocument, expected: &Value, label: &str) {
    let nodes: Vec<_> = doc
        .nodes()
        .map(|node| (node.kind().name(), node.range().start, node.range().end))
        .collect();
    assert_eq!(json!(nodes), *expected, "{label}: tree");
}

fn configured_state(source: &str, calls: &Arc<Mutex<Vec<Value>>>) -> EditorState {
    let calls = calls.clone();
    let mut filter = CompletionItem::new("custom-filter");
    filter.kind = Some("function".into());
    EditorState::with_extensions(
        source,
        liquid_configured(LiquidSupportConfig {
            filters: &[filter],
            properties: Some(Arc::new(move |path, state, at, explicit| {
                assert!(state.text().as_str().is_char_boundary(at));
                calls.lock().unwrap().push(json!([path, at, explicit]));
                let mut item = CompletionItem::new(format!("member:{}", path.join(".")));
                item.kind = Some("property".into());
                vec![item]
            })),
            ..Default::default()
        }),
    )
    .unwrap()
}

fn assert_queries(state: &EditorState, calls: &Mutex<Vec<Value>>, expected: &Value, label: &str) {
    for query in expected.as_array().unwrap() {
        let at = offset(&query["at"]);
        let explicit = query["explicit"].as_bool().unwrap();
        calls.lock().unwrap().clear();
        let results: Vec<_> = state
            .language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before)
            .iter()
            .map(|complete| {
                complete(state, at, explicit).map(|result| {
                    let sample: Vec<_> = result
                        .options
                        .iter()
                        .take(5)
                        .map(|o| (&o.label, &o.kind))
                        .collect();
                    json!([result.from, result.to, result.options.len(), sample])
                })
            })
            .collect();
        assert_eq!(
            json!(results),
            query["results"],
            "{label}: byte {at}, explicit={explicit}"
        );
        assert_eq!(
            json!(*calls.lock().unwrap()),
            query["calls"],
            "{label}: callbacks at byte {at}"
        );
    }
}

#[test]
fn malformed_liquid_expressions_keep_the_valid_prefix_and_route_the_tail_to_html() {
    for line in include_str!("fixtures/liquid_expression_recovery.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let doc = LiquidDocument::parse(Text::new(source));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut state = configured_state(source, &calls);
        let before = &row["before"];
        assert_tree(&doc, &before["nodes"], name);
        assert_queries(&state, &calls, &before["queries"], name);

        if let Some(edit) = row.get("edit") {
            let label = format!("{name}: after edit");
            let changes = ChangeSet::single(Change::new(
                offset(&edit["from"])..offset(&edit["to"]),
                edit["insert"].as_str().unwrap(),
            ))
            .unwrap();
            let retained = state.clone();
            state.update(Transaction::new(changes.clone())).unwrap();
            let doc = doc.reparse(&changes).unwrap();
            let after = &edit["after"];
            assert_tree(&doc, &after["nodes"], &label);
            assert_queries(&state, &calls, &after["queries"], &label);
            assert_tree(
                &LiquidDocument::parse(state.text().clone()),
                &after["nodes"],
                &label,
            );
            let fresh = configured_state(state.text().as_str(), &calls);
            assert_queries(&fresh, &calls, &after["queries"], &label);
            assert_queries(&retained, &calls, &before["queries"], name);
        }
    }
}
