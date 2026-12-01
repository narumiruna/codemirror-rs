use codemirror_rs::{
    EditorState, Text, Transaction,
    search::{self, CursorOptions, RegExpCursor, SearchError, SearchOptions, SearchQuery},
};
use serde_json::{Value, json};

#[test]
fn bounded_ascii_properties_match_pinned_cursors() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/search_regexp_ascii_properties.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["source"].as_str().unwrap();
        let pattern = row["pattern"].as_str().unwrap();
        let text = Text::new(source);
        let result = RegExpCursor::in_range(
            &text,
            pattern,
            0..text.len(),
            CursorOptions {
                ignore_case: row["ignoreCase"].as_bool().unwrap(),
                whole_word: false,
            },
        );
        let actual = match result {
            Ok(cursor) => {
                let hits: Vec<_> = cursor
                    .map(|hit| {
                        assert_eq!(hit.text, &source[hit.range.clone()]);
                        json!([hit.range.start, hit.range.end, hit.captures])
                    })
                    .collect();
                json!(hits)
            }
            Err(error) => json!(error.to_string()),
        };
        if actual != row["matches"] {
            mismatches.push(format!(
                "{}: expected {}, got {actual}",
                row["name"], row["matches"]
            ));
            continue;
        }
        if let Some(replacement) = row["replacement"].as_str() {
            let options = SearchOptions {
                case_sensitive: !row["ignoreCase"].as_bool().unwrap(),
                regexp: true,
                ..SearchOptions::default()
            };
            let mut state =
                EditorState::with_extensions(source, search::extension(options)).unwrap();
            let query = SearchQuery::new(pattern, options)
                .unwrap()
                .with_replacement(replacement);
            state
                .update(Transaction::default().with_effects([search::set_search_query(query)]))
                .unwrap();
            let edit = search::replace_all(&state).unwrap();
            let changes: Vec<_> = edit
                .changes()
                .changes()
                .map(|(range, insert)| json!([range.start, range.end, insert]))
                .collect();
            let event = edit.user_event().map(str::to_owned);
            state.update(edit).unwrap();
            assert_eq!(
                json!({"changes": changes, "text": state.text().as_str(), "event": event}),
                row["replaced"],
                "{} replacement",
                row["name"]
            );
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn other_properties_and_unbounded_work_still_use_the_existing_limits() {
    let text = Text::new("🦀ASCIIα");
    for pattern in [
        r"(?=\p{ASCII}+)",
        r"(?=[\p{AHex}]{17})",
        r"(?=(\p{ASCII})*)",
        r"(?=\p{Script=Greek})",
        r"(?=\p{Ascii})",
        r"(?=[\p{AHex}]){2}",
        r"(?=[\p{ASCII}-z])",
        r"(?=\P{AHex)",
    ] {
        assert!(
            matches!(
                RegExpCursor::new(&text, pattern),
                Err(SearchError::InvalidRegExp(_))
            ),
            "{pattern}"
        );
    }
}
