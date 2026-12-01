use codemirror_rs::{
    EditorState, Text, Transaction,
    search::{self, CursorOptions, RegExpCursor, SearchMatch, SearchOptions, SearchQuery},
    view::ANNOUNCE,
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_regexp_negated_properties.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn hit(found: SearchMatch<'_>) -> Value {
    let mut items = vec![json!(found.range.start), json!(found.range.end)];
    items.extend(found.captures.into_iter().map(|capture| json!(capture)));
    json!(items)
}

#[test]
fn complements_fold_before_matching_but_after_subtraction() {
    let mut failures = Vec::new();
    for row in rows("match") {
        let id = row["id"].as_str().unwrap();
        let doc = row["doc"].as_str().unwrap();
        let pattern = row["pattern"].as_str().unwrap();
        let case_sensitive = row["sensitive"].as_bool().unwrap();
        let options = SearchOptions {
            regexp: true,
            case_sensitive,
            ..SearchOptions::default()
        };
        let Ok(query) = SearchQuery::new(pattern, options) else {
            failures.push(format!("{id}: valid pattern rejected"));
            continue;
        };
        let query = query.with_replacement(row["replace"].as_str().unwrap());
        let mut state = EditorState::with_extensions(doc, search::extension(options)).unwrap();
        let direct: Vec<_> = RegExpCursor::in_range(
            state.text(),
            pattern,
            0..doc.len(),
            CursorOptions {
                ignore_case: !case_sensitive,
                ..CursorOptions::default()
            },
        )
        .unwrap()
        .map(hit)
        .collect();
        if json!(direct) != row["matches"] {
            failures.push(format!("{id}: got {direct:?}, expected {}", row["matches"]));
            continue;
        }
        let bound = query.in_state(&state);
        let matches: Vec<_> = bound.cursor(0..doc.len()).unwrap().map(hit).collect();
        assert_eq!(json!(matches), row["matches"], "{id}: state cursor");
        assert_eq!(
            json!(bound.find_next(doc.len()..doc.len()).unwrap().map(hit)),
            row["next"],
            "{id}: next wrap"
        );
        assert_eq!(
            json!(bound.find_previous(0..0).unwrap().map(hit)),
            row["previous"],
            "{id}: previous wrap"
        );
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let replacement = search::replace_all(&state);
        if row["event"].is_null() {
            assert!(replacement.is_none(), "{id}: no replacement");
        } else {
            let tx = replacement.unwrap();
            let announce: Vec<_> = tx
                .effects()
                .iter()
                .filter_map(|effect| effect.get(&ANNOUNCE))
                .collect();
            assert_eq!(json!(announce), row["announce"], "{id}");
            assert_eq!(json!(tx.user_event()), row["event"], "{id}");
            state.update(tx).unwrap();
        }
        assert_eq!(state.text().as_str(), row["after"], "{id}");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn translation_does_not_admit_invalid_property_syntax() {
    let text = Text::new("a");
    let options = SearchOptions {
        regexp: true,
        ..SearchOptions::default()
    };
    for row in rows("invalid") {
        let id = row["id"].as_str().unwrap();
        let pattern = row["pattern"].as_str().unwrap();
        assert!(
            !SearchQuery::from_input(pattern, options).is_valid(),
            "{id}"
        );
        assert!(
            RegExpCursor::in_range(
                &text,
                pattern,
                0..text.len(),
                CursorOptions {
                    ignore_case: true,
                    ..CursorOptions::default()
                },
            )
            .is_err(),
            "{id}"
        );
    }
}
