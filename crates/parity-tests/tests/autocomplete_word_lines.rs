//! Replay `fixtures/autocomplete_word_lines.mjs` with native byte offsets.

use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    autocomplete::session::{CompletionConfig, CompletionSession, SourceId, complete_any_word},
    line_projection::editor_line_extension,
    word_characters,
};
use serde_json::{Value, json};

fn replay(include: impl Fn(&str) -> bool) {
    for row in include_str!("fixtures/autocomplete_word_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        if !include(name) {
            continue;
        }
        let doc = row["doc"].as_str().unwrap();
        let separator = row["separator"].as_str();
        let caret = row["caret"].as_u64().unwrap() as usize;
        let word_chars = Arc::<str>::from(row["wordChars"].as_str().unwrap());
        for preset in [true, false] {
            let extensions = Extension::group([
                separator.map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into())),
                if preset {
                    editor_line_extension()
                } else {
                    Extension::default()
                },
                word_characters({
                    let word_chars = word_chars.clone();
                    move |_, _| Some(word_chars.clone())
                }),
            ]);
            let state = EditorState::create_from_text(
                Text::new(doc),
                Some(EditorSelection::single(caret, caret)),
                extensions,
            )
            .unwrap();
            let mut session =
                CompletionSession::new(&state, CompletionConfig::default(), [SourceId(1)]);
            session.start(row["explicit"].as_bool().unwrap(), Duration::ZERO);
            let [query] = session
                .take_queries(Duration::from_millis(100))
                .try_into()
                .unwrap();
            let actual = complete_any_word(&query).map(|result| {
                let options: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| (&item.kind, &item.label))
                    .collect();
                json!([result.from, options])
            });
            assert_eq!(
                json!(actual),
                row["result"],
                "{name}, separator: {separator:?}, preset: {preset}"
            );
        }
    }
}

#[test]
fn word_prefix_stops_at_the_editor_line_start() {
    replay(|name| name != "after-crlf");
}

#[test]
fn word_options_do_not_cross_editor_lines() {
    replay(|name| name == "after-crlf");
}
