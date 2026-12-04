use codemirror_rs::{
    Assoc, LanguageData,
    language::{
        angular::angular_utf16_extension, css::css_language, html::html_language,
        javascript::javascript_language, lezer::unit_highlight_snapshot,
    },
    utf16::{
        EditorSelection, EditorState, Extension, TextInput, close_brackets::CloseBracketData,
        commands::CommentTokens,
    },
};
use serde_json::{Value, json};

fn rows(capture: &str) -> impl Iterator<Item = Value> {
    capture
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn position(source: &str, byte: &Value) -> usize {
    let prefix = &source[..byte.as_u64().unwrap() as usize];
    prefix.encode_utf16().count() - prefix.matches("\r\n").count()
}

fn state(source: &str, extra: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Units(&units(source)),
        EditorSelection::single(0, 0),
        Extension::group([angular_utf16_extension(), extra]),
    )
    .unwrap()
}

#[test]
fn directional_data_matches_the_captured_angular_wrapper() {
    let (html, css, js) = (
        html_language(),
        css_language(),
        javascript_language(Default::default()),
    );
    let data = Extension::group([
        html.utf16_data(LanguageData::default().with("probe", "html")),
        css.utf16_data(LanguageData::default().with("probe", "css")),
        js.utf16_data(LanguageData::default().with("probe", "js")),
    ]);
    let triggers = ["}", "  ]", "</div>", " default:", " {", " abc"].map(units);
    for row in rows(include_str!("fixtures/language_data_vue_angular.jsonl")) {
        if row["active"] != "A" || !(row["exts"].is_null() || row["exts"] == json!(["A"])) {
            continue;
        }
        let source = row["source"].as_str().unwrap();
        let state = state(source, data.clone());
        for probe in row["queries"].as_array().unwrap() {
            let pos = position(source, &probe["at"]);
            let label = format!("{}: {}", row["name"], probe["label"]);
            for (side, expected) in [Assoc::Before, Assoc::After]
                .into_iter()
                .zip(probe["sides"].as_array().unwrap())
            {
                let actual = state.language_data_at::<&str>("probe", pos, side).unwrap();
                assert_eq!(
                    actual.first().copied(),
                    expected["facet"].as_str(),
                    "{label} {side:?}"
                );
                assert_eq!(actual.len(), usize::from(!expected["facet"].is_null()));
                assert_eq!(
                    [
                        html.is_active_at_utf16(&state, pos, side).unwrap(),
                        css.is_active_at_utf16(&state, pos, side).unwrap(),
                        js.is_active_at_utf16(&state, pos, side).unwrap()
                    ],
                    ["html", "css", "js"].map(|id| expected["facet"] == id),
                    "{label} {side:?}",
                );
                let comments = state
                    .language_data_at::<CommentTokens>("commentTokens", pos, side)
                    .unwrap()
                    .into_iter()
                    .map(|row| {
                        let decode = |token: &[u16]| String::from_utf16(token).unwrap();
                        (
                            row.line.as_deref().map(decode),
                            row.block
                                .as_ref()
                                .map(|(open, close)| [decode(open), decode(close)]),
                        )
                    })
                    .collect::<Vec<_>>();
                assert_eq!(json!(comments), expected["comments"], "{label} {side:?}");
                let close = state
                    .language_data_at::<CloseBracketData>("closeBrackets", pos, side)
                    .unwrap();
                let close = close
                    .iter()
                    .map(|row| {
                        row.brackets.as_ref().map(|parts| {
                            parts
                                .iter()
                                .map(|token| String::from_utf16(token).unwrap())
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect::<Vec<_>>();
                let expected_close: Vec<_> = expected["brackets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| &row[0])
                    .collect();
                assert_eq!(json!(close), json!(expected_close), "{label} {side:?}");
                let indent = state
                    .language_data_at::<fn(&[u16]) -> bool>("indentOnInput", pos, side)
                    .unwrap();
                assert_eq!(
                    json!(
                        indent
                            .into_iter()
                            .map(|test| triggers.each_ref().map(|line| test(line)))
                            .collect::<Vec<_>>()
                    ),
                    expected["indent"],
                    "{label} {side:?}"
                );
            }
        }
    }
}

fn append_highlight(tags: &mut Vec<(usize, usize, String)>, start: usize, end: usize, tag: String) {
    if let Some(last) = tags
        .last_mut()
        .filter(|last| last.1 == start && last.2 == tag)
    {
        last.1 = end;
    } else {
        tags.push((start, end, tag));
    }
}

#[test]
fn mounted_highlights_match_captured_angular_recovery_cases() {
    let captures = [
        include_str!("fixtures/angular_binding_recovery.jsonl"),
        include_str!("fixtures/angular_directive_recovery.jsonl"),
        include_str!("fixtures/angular_empty_scripts.jsonl"),
    ];
    for row in captures.into_iter().flat_map(rows) {
        let source = row["input"].as_str().unwrap();
        let state = state(source, Extension::default());
        let snapshot = unit_highlight_snapshot(&state).unwrap().unwrap();
        let mut actual = Vec::new();
        for span in snapshot.highlights(0..state.text().len()).unwrap() {
            let tag = span
                .tags
                .iter()
                .map(|tag| {
                    let mut name = tag.name().to_owned();
                    for modifier in tag.modifiers() {
                        name.push_str(&format!(".{modifier:?}").to_ascii_lowercase());
                    }
                    name
                })
                .collect::<Vec<_>>()
                .join("+");
            append_highlight(&mut actual, span.range.start, span.range.end, tag);
        }
        let mut expected = Vec::new();
        for entry in row["highlights"].as_array().unwrap() {
            append_highlight(
                &mut expected,
                position(source, &entry[0]),
                position(source, &entry[1]),
                entry[2].as_str().unwrap().into(),
            );
        }
        assert_eq!(actual, expected, "{}", row["name"]);
    }
}
