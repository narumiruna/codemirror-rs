use codemirror_rs::{
    EditorState, Text, Transaction,
    search::{self, CursorOptions, RegExpCursor, SearchError, SearchOptions, SearchQuery},
};
use serde_json::{Value, json};

#[test]
fn bounded_properties_match_pinned_cursors_and_replacements() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/search_regexp_bounded_properties.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] == "pin" {
            continue;
        }
        let source = row["source"].as_str().unwrap();
        let pattern = row["pattern"].as_str().unwrap();
        let ignore_case = row["ignoreCase"].as_bool().unwrap();
        let text = Text::new(source);
        let matches = RegExpCursor::in_range(
            &text,
            pattern,
            0..text.len(),
            CursorOptions {
                ignore_case,
                whole_word: false,
            },
        )
        .map(|cursor| {
            cursor
                .map(|hit| {
                    assert_eq!(hit.text, &source[hit.range.clone()]);
                    json!([hit.range.start, hit.range.end, hit.captures])
                })
                .collect::<Vec<_>>()
        });
        let replaced = row["replacement"]
            .as_str()
            .map(|replacement| replace_all(source, pattern, ignore_case, replacement));
        let actual = json!({
            "matches": matches.map_or_else(|err| json!(err.to_string()), |hits| json!(hits)),
            "replaced": replaced.map(|result| result.unwrap_or_else(|err| json!(err.to_string()))),
        });
        let expected = json!({"matches": row["matches"], "replaced": row["replaced"]});
        if actual != expected {
            mismatches.push(format!(
                "{}: expected {expected}, got {actual}",
                row["name"]
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

fn replace_all(
    source: &str,
    pattern: &str,
    ignore_case: bool,
    replacement: &str,
) -> Result<Value, SearchError> {
    let options = SearchOptions {
        case_sensitive: !ignore_case,
        regexp: true,
        ..SearchOptions::default()
    };
    let mut state = EditorState::with_extensions(source, search::extension(options)).unwrap();
    let query = SearchQuery::new(pattern, options)?.with_replacement(replacement);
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
    Ok(json!({"changes": changes, "text": state.text().as_str(), "event": event}))
}

#[test]
fn bounded_properties_do_not_bypass_syntax_or_work_checks() {
    let text = Text::new("🦀 a\u{0085}_");
    for pattern in [
        r"(?=\p{White_Space}+)",
        r"(?=[\P{Pat_WS}]{17})",
        r"(?=(?:[\P{White_Space}]?){16})",   // Too many paths.
        r"(?=\p{Letter}{16}\P{Letter}{16})", // Too much total work.
        r"(?=(\p{Letter}{4}))",              // Too much capture work.
        r"(?=[\p{White_Space}-x])",
        r"(?=\p{white_space})",
        r"(?=\p{PWS})",
        r"(?=\p{WSpace)",
        r"(?=\p{RGI_Emoji})", // Properties of strings require `v`.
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
