use codemirror_rs::{
    EditorState, Text, Transaction,
    search::{self, RegExpCursor, SearchMatch, SearchOptions, SearchQuery},
    view::ANNOUNCE,
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_regexp_duplicate_names.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

const OPTIONS: SearchOptions = SearchOptions {
    case_sensitive: true,
    whole_word: false,
    regexp: true,
    literal: false,
};

fn hit(found: SearchMatch<'_>) -> Value {
    let mut items = vec![json!(found.range.start), json!(found.range.end)];
    items.extend(found.captures.into_iter().map(|capture| json!(capture)));
    json!(items)
}

#[test]
fn disjoint_duplicate_names_preserve_numbered_slots_and_replace_all() {
    let mut failures = Vec::new();
    for row in rows("match") {
        let id = row["id"].as_str().unwrap();
        let doc = row["doc"].as_str().unwrap();
        let pattern = row["pattern"].as_str().unwrap();
        let Ok(query) = SearchQuery::new(pattern, OPTIONS) else {
            failures.push(id.to_owned());
            continue;
        };
        let query = query.with_replacement(row["replace"].as_str().unwrap());
        let mut state = EditorState::with_extensions(doc, search::extension(OPTIONS)).unwrap();
        assert_eq!(
            json!(
                RegExpCursor::new(state.text(), pattern)
                    .unwrap()
                    .map(hit)
                    .collect::<Vec<_>>()
            ),
            row["matches"],
            "{id}: standalone cursor"
        );
        let bound = query.in_state(&state);
        let matches: Vec<_> = bound.cursor(0..doc.len()).unwrap().map(hit).collect();
        assert_eq!(json!(matches), row["matches"], "{id}: state cursor");
        assert_eq!(
            hit(bound.find_next(doc.len()..doc.len()).unwrap().unwrap()),
            row["next"],
            "{id}: next wrap"
        );
        assert_eq!(
            hit(bound.find_previous(0..0).unwrap().unwrap()),
            row["previous"],
            "{id}: previous wrap"
        );
        state
            .update(Transaction::default().with_effects([search::set_search_query(query)]))
            .unwrap();
        let tx = search::replace_all(&state).unwrap();
        let announce: Vec<_> = tx
            .effects()
            .iter()
            .filter_map(|effect| effect.get(&ANNOUNCE))
            .collect();
        assert_eq!(json!(announce), row["announce"], "{id}");
        assert_eq!(json!(tx.user_event()), row["event"], "{id}");
        state.update(tx).unwrap();
        assert_eq!(
            state.text().as_str(),
            row["after"].as_str().unwrap(),
            "{id}"
        );
    }
    assert!(failures.is_empty(), "valid patterns rejected: {failures:?}");
}

#[test]
fn duplicate_names_that_share_a_branch_are_invalid() {
    let text = Text::new("a");
    for row in rows("invalid") {
        let id = row["id"].as_str().unwrap();
        let pattern = row["pattern"].as_str().unwrap();
        assert!(
            !SearchQuery::from_input(pattern, OPTIONS).is_valid(),
            "{id}"
        );
        assert!(RegExpCursor::new(&text, pattern).is_err(), "{id}");
    }
}

#[test]
fn duplicate_names_do_not_relax_backtracking_limits() {
    for pattern in [
        r"(?:(?<n>a+)|(?<n>b))\k<n>",                     // Unbounded repeat.
        r"(?:(?<n>a)|(?<n>b))\k<n>{17}",                  // Repeat count.
        r"(?:(?<n>a)|(?<n>b)){16}\k<n>",                  // Path count.
        r"(?:(?<n>[abcde]{16})|(?<n>b))\k<n>",            // Capture work.
        r"(?:(?<n>a{15}b{15})|(?<n>c{15}d{15}))\k<n>{2}", // Expanded reference work.
    ] {
        assert!(
            !SearchQuery::from_input(pattern, OPTIONS).is_valid(),
            "{pattern}"
        );
    }
}
