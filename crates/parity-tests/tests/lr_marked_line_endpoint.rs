use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR, Text,
    language::{
        brackets::{BracketConfig, BracketDirection},
        lezer::{CLOSED_BY, OPENED_BY},
    },
    language_data::{NativeSyntax, attached_language_snapshot, cpp_language},
};
use serde_json::{Value, json};

#[test]
fn configured_lr_handles_can_end_after_a_content_cr() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/lr_marked_line_endpoint.jsonl")).unwrap();
    let cpp = cpp_language().with_node_props(&[
        CLOSED_BY.add(|row| row.is("LineComment").then(|| vec!["LineComment".into()])),
        OPENED_BY.add(|row| row.is("LineComment").then(|| vec!["LineComment".into()])),
    ]);
    let lines: Vec<_> = row["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    let state = EditorState::create_from_text(
        Text::from_lines(&lines),
        None,
        Extension::group([
            cpp.extension(),
            LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
        ]),
    )
    .unwrap();
    let snapshot = attached_language_snapshot(&state).unwrap();
    let NativeSyntax::Cpp(doc) = snapshot.syntax() else {
        panic!("expected C++")
    };
    for check in row["checks"].as_array().unwrap() {
        let at: usize = serde_json::from_value(check[0].clone()).unwrap();
        let direction = if check[1] == 1 {
            BracketDirection::Forward
        } else {
            BracketDirection::Backward
        };
        let hit = doc
            .match_bracket_at(at, direction, BracketConfig::default())
            .expect("configured line-comment handle");
        assert_eq!(
            json!([
                [hit.start.start, hit.start.end],
                hit.end.map(|range| [range.start, range.end]),
                hit.matched
            ]),
            check[2]
        );
    }
}
