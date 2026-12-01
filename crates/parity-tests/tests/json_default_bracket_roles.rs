use std::sync::Arc;

use codemirror_rs::{
    EditorState,
    language::{
        brackets::BracketConfig,
        lezer::{BRACKET_MATCHING_HANDLE, CLOSED_BY, LrBracketHandle, OPENED_BY},
    },
    language_data::{NativeSyntax, attached_language_snapshot, json_language},
};
use serde_json::{Value, json};

#[test]
fn default_json_caret_matching_honors_configured_roles_and_handles() {
    let handle: LrBracketHandle = Arc::new(|node| node.children().nth(1));
    let language = json_language().with_node_props(&[
        CLOSED_BY.add(|row| (row.name() == "Array").then(|| vec!["Object".into()])),
        OPENED_BY.add(|row| (row.name() == "Object").then(|| vec!["Array".into()])),
        BRACKET_MATCHING_HANDLE
            .add(move |row| matches!(row.name(), "Array" | "Object").then(|| Some(handle.clone()))),
    ]);
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/json_default_bracket_roles.json")).unwrap();
    let source = fixture["source"].as_str().unwrap();
    let state = EditorState::with_extensions(source, language.extension()).unwrap();
    let snapshot = attached_language_snapshot(&state).unwrap();
    let NativeSyntax::Json(doc) = snapshot.syntax() else {
        unreachable!()
    };
    for probe in fixture["hits"].as_array().unwrap() {
        let head = probe[0].as_u64().unwrap() as usize;
        let hit = doc.bracket_near(head);
        let span = |range: &std::ops::Range<usize>| [range.start, range.end];
        let actual = hit
            .as_ref()
            .map(|hit| json!([span(&hit.start), hit.end.as_ref().map(span), hit.matched]));
        assert_eq!(json!(actual), probe[1], "at byte {head}");
        assert_eq!(
            hit,
            doc.bracket_near_with_config(head, BracketConfig::default())
        );
    }
    for (at, byte) in source.bytes().enumerate() {
        if !source.is_char_boundary(at) || byte == b'\n' && source.as_bytes()[..at].ends_with(b"\r")
        {
            assert_eq!(doc.bracket_near(at), None, "invalid byte {at}");
        }
    }
    assert_eq!(doc.bracket_near(source.len() + 1), None);
}
