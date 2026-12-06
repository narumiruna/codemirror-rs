use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::language::{
    css::css_language,
    html::html_language,
    javascript::{JavascriptOptions, javascript_language},
};
use codemirror_state::{
    LanguageData,
    utf16::{EditorSelection, EditorState, Extension, TextInput},
};
use serde_json::Value;

#[test]
fn jsx_siblings_keep_mount_selection_and_comment_metadata() {
    check(false);
    check(true);
}

fn check(strict: bool) {
    let html = html_language()
        .with_stock_mounts()
        .configure(None, Some(strict));
    let probe = |value| LanguageData::default().with("probe", value);
    let extensions = Extension::group([
        html.utf16_extension(),
        html.utf16_data(probe('H')),
        css_language().utf16_data(probe('C')),
        javascript_language(JavascriptOptions::default()).utf16_data(probe('J')),
    ]);
    let mut queries = 0;
    let mut jsx_comments = 0;
    for line in include_str!("fixtures/html_jsx_mount_roots.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            extensions.clone(),
        )
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let sides = row["sides"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                v.as_f64().unwrap_or_else(|| match v.as_str().unwrap() {
                    "Infinity" => f64::INFINITY,
                    "-Infinity" => f64::NEG_INFINITY,
                    value => value.parse().unwrap(),
                })
            })
            .collect::<Vec<_>>();
        let mut runs = row["runs"].as_array().unwrap().iter().peekable();
        let mut expected = "";
        for at in 0..=units.len() + 1 {
            if runs.peek().is_some_and(|run| run[0] == at) {
                expected = runs.next().unwrap()[1].as_str().unwrap();
                assert_eq!(expected.len(), sides.len() * 2);
            }
            for (index, &side) in sides.iter().enumerate() {
                let metadata = state
                    .language_data_at_with_side::<char>("probe", at, side)
                    .unwrap();
                let want = expected.as_bytes()[index * 2] as char;
                assert_eq!(metadata, [want], "{name}: unit {at} side {side}");
                queries += 1;
                let rows = state
                    .language_data_at_with_side::<CommentTokens>("commentTokens", at, side)
                    .unwrap();
                let comment =
                    rows.first()
                        .and_then(|row| row.block.as_ref())
                        .map_or(b'-', |(open, _)| match open.as_slice() {
                            [123, 47, 42] => b'X',
                            [60, 33, 45, 45] => b'H',
                            [47, 42] => b'B',
                            other => panic!("unexpected comment opening {other:?}"),
                        });
                assert_eq!(
                    comment,
                    expected.as_bytes()[index * 2 + 1],
                    "{name}: comments at {at} side {side}"
                );
                jsx_comments += usize::from(comment == b'X');
            }
        }
        assert!(runs.next().is_none());
    }
    assert_eq!(queries, 37_128);
    assert!(jsx_comments > 0);
}
