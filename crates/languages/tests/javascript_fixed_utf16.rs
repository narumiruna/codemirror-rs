use std::sync::Arc;

use codemirror_autocomplete::autocomplete::{
    snippet::utf16::{active_snippet, next_snippet_field},
    utf16::{PickedCompletion, completion_sources_at, picked_completion},
};
use codemirror_language::utf16::{INDENT_UNIT, IndentStyle};
use codemirror_languages::language::{
    css::utf16::css_completion_source,
    html::utf16::{html_completion_source, html_extension},
    javascript::{
        JavascriptOptions,
        utf16::{
            apply_javascript_completion, javascript_extension, keyword_completion_source,
            local_completion_source,
        },
    },
};
use codemirror_state::utf16::{EditorSelection, EditorState, Extension, Text, TextInput};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}

fn state(lines: &Value, pos: usize, extension: Extension) -> EditorState {
    let units: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    let text = Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(pos, pos),
        Extension::group([
            extension,
            INDENT_UNIT.of(IndentStyle::parse("    ").unwrap()),
        ]),
    )
    .unwrap()
}

fn string(units: &[u16]) -> String {
    String::from_utf16(units).unwrap()
}

fn frame(state: &EditorState, scroll: bool, pick: Option<&PickedCompletion>) -> Value {
    json!({
        "lines": state.text().to_lines(), "selection": serde_json::from_str::<Value>(&state.selection().to_json()).unwrap(),
        "scroll": scroll, "active": next_snippet_field(state).unwrap().is_some(),
        "picked": pick.map(|item| json!([string(&item.label), string(item.detail.as_ref().unwrap()), true]))
    })
}

#[test]
fn fixed_catalog_and_snippet_application_match_the_pin() {
    for line in include_str!("fixtures/javascript_fixed_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["language"].as_str().unwrap();
        let opts = JavascriptOptions {
            typescript: matches!(name, "ts" | "tsx"),
            jsx: matches!(name, "jsx" | "tsx"),
        };
        let extension = if name == "html" {
            html_extension()
        } else {
            javascript_extension(opts)
        };
        let source = keyword_completion_source(opts.typescript);
        for (index, probe) in row["probes"].as_array().unwrap().iter().enumerate() {
            let pos = offset(&probe["pos"]);
            let doc = state(&probe["lines"], pos, extension.clone());
            let sources = completion_sources_at(&doc, pos).unwrap();
            assert_eq!(sources.len(), 2, "{name}: {:?}", probe["name"]);
            assert!(
                Arc::ptr_eq(&sources[0], source)
                    && Arc::ptr_eq(&sources[1], local_completion_source())
            );
            let output = [false, true].map(|explicit| {
                let res = source(&doc, pos, explicit).unwrap();
                res.map_or(Value::Null, |result| {
                    if index == 0 {
                        let got: Vec<_> = result
                            .options
                            .iter()
                            .map(|item| {
                                json!([
                                    string(&item.label),
                                    item.detail.as_deref().map(string),
                                    item.kind.as_deref().map(string),
                                    item.snippet.is_some(),
                                ])
                            })
                            .collect();
                        assert_eq!(json!(got), row["catalog"], "{name}");
                    }
                    let valid =
                        [vec![], vec![97, 95, 49], vec![120, 32, 121], vec![0xdc00]].map(|units| {
                            result.valid_for.as_ref().unwrap()(&units, 0..units.len(), &doc)
                        });
                    json!([result.from, result.to, valid])
                })
            });
            assert_eq!(
                json!(output),
                probe["results"],
                "{name}: {:?}",
                probe["name"]
            );
        }
        let action = &row["action"];
        let pos = offset(&action["pos"]);
        let start = state(&action["lines"], pos, extension);
        let result = source(&start, pos, true).unwrap().unwrap();
        let option = result
            .options
            .iter()
            .find(|item| {
                action["label"] == string(&item.label)
                    && item
                        .detail
                        .as_deref()
                        .is_some_and(|detail| action["detail"] == string(detail))
            })
            .unwrap();
        let applied = apply_javascript_completion(&start, result.ready(pos).range, option)
            .unwrap()
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            applied.annotation(picked_completion()),
            Some(option.as_ref())
        );
        assert!(applied.is_user_event("input.complete"));
        let mut doc = applied.state;
        let mut frames = vec![frame(&doc, applied.scroll_into_view, Some(option))];
        while let Some(next) = next_snippet_field(&doc).unwrap() {
            let applied = next.apply(&doc).unwrap();
            doc = applied.state;
            frames.push(frame(&doc, applied.scroll_into_view, None));
        }
        assert!(active_snippet(&doc).unwrap().is_none());
        assert_eq!(json!(frames), action["frames"], "{name}");
    }
}

#[test]
fn stock_html_bundle_keeps_css_and_markup_sources_separate() {
    let text: Vec<_> = "<main><style>p{col}</style></main>"
        .encode_utf16()
        .collect();
    let doc = state(&json!([text]), 2, html_extension());
    let markup = completion_sources_at(&doc, 3).unwrap();
    let css = completion_sources_at(&doc, 17).unwrap();
    assert_eq!(markup.len(), 1);
    assert!(Arc::ptr_eq(&markup[0], html_completion_source()));
    assert_eq!(css.len(), 1);
    assert!(Arc::ptr_eq(&css[0], css_completion_source()));
}
