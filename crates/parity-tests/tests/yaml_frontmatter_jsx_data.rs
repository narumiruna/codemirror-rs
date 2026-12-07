use codemirror_rs::{
    language::{
        javascript::{JavascriptOptions, javascript_language},
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    utf16::{EditorSelection, EditorState, Text, TextInput, commands::CommentTokens},
};
use serde_json::Value;

#[test]
fn mounted_jsx_comment_metadata_follows_pinned_wrapper_coordinates() {
    for line in include_str!("fixtures/yaml_frontmatter_jsx_data.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let language = javascript_language(JavascriptOptions {
            jsx: mode != "ordinary JavaScript",
            typescript: mode.starts_with("tsx"),
        })
        .configure(row["strict"].as_bool(), None);
        let wrapper = YamlUnitFrontmatterLanguage::new(move |units| language.parse_utf16(units));
        let parts: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&parts.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            wrapper.extension(),
        )
        .unwrap();
        let mut expected = row["data"].as_str().unwrap().chars();
        for at in 0..=doc.len() + 1 {
            for side in row["sides"].as_array().unwrap() {
                let side = side
                    .as_f64()
                    .unwrap_or_else(|| match side.as_str().unwrap() {
                        "Infinity" => f64::INFINITY,
                        "-Infinity" => f64::NEG_INFINITY,
                        text => text.parse().unwrap(),
                    });
                let rows = state
                    .language_data_at_with_side::<CommentTokens>("commentTokens", at, side)
                    .unwrap();
                let actual = rows.first().map_or('-', |row| {
                    if let Some((open, _)) = &row.block {
                        match open.as_slice() {
                            [123, 47, 42] => 'X',
                            [47, 42] => 'J',
                            other => panic!("unexpected block comment {other:?}"),
                        }
                    } else if row.line.as_deref() == Some(&[35]) {
                        'Y'
                    } else {
                        '-'
                    }
                });
                assert_eq!(Some(actual), expected.next(), "{mode} at {at} side {side}");
            }
        }
        assert!(expected.next().is_none());
        let syntax = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
        let body = syntax.body.as_ref().unwrap();
        let raw = body.tree.raw();
        if row["cold"].as_bool().unwrap() || raw.cold_name_at(0, 1.0).is_some() {
            for (pos, expected) in row["names"].as_array().unwrap().iter().enumerate() {
                for (side, name) in [-1.0, 0.0, 1.0]
                    .into_iter()
                    .zip(expected.as_array().unwrap())
                {
                    assert_eq!(
                        raw.cold_name_at(pos, side),
                        name.as_str(),
                        "{mode} packed name at {pos}/{side}"
                    );
                }
            }
        }
    }
}
