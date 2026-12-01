use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    search::{
        SearchOptions, SearchPanelInput, SearchQuery, extension, get_search_query,
        open_search_panel, set_search_query,
    },
};
use serde_json::{Value, json};

fn query(state: &EditorState) -> Value {
    let query = get_search_query(state);
    json!({
        "search": query.search(),
        "replace": query.replacement_text(),
        "literal": query.options().literal,
    })
}

#[test]
fn explicit_lf_preserves_content_cr_when_seeding_search() {
    let mut failures = Vec::new();
    for line in include_str!("fixtures/search_default_query_lf.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["source"].as_str().unwrap();
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()));
        let options = SearchOptions {
            literal: row["literal"].as_bool().unwrap(),
            ..SearchOptions::default()
        };
        let native =
            EditorState::create_from_text(Text::new(source), None, separator.clone()).unwrap();
        let parsed = EditorState::create(source, None, separator).unwrap();
        let expected = json!({
            "derived": row["derived"], "installed": row["installed"], "opened": row["opened"],
        });
        for (storage, mut state) in [("raw", native), ("parsed", parsed)] {
            let selection = EditorSelection::single(state.text().len(), 0);
            state
                .update(Transaction::default().with_selection(selection))
                .unwrap();
            let derived = query(&state);
            state
                .update(
                    Transaction::default().with_effects([Extension::append(extension(options))]),
                )
                .unwrap();
            let installed = query(&state);
            let fallback = SearchQuery::new("stored", options)
                .unwrap()
                .with_replacement("keep");
            state
                .update(Transaction::default().with_effects([set_search_query(fallback)]))
                .unwrap();
            let open = open_search_panel(&state, SearchPanelInput::Missing).unwrap();
            state.update(open).unwrap();
            let actual =
                json!({"derived": derived, "installed": installed, "opened": query(&state)});
            if actual != expected {
                failures.push(format!(
                    "{} ({storage}): expected {expected}, got {actual}",
                    row["id"].as_str().unwrap()
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
