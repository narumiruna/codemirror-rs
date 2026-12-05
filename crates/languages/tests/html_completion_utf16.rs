use std::{sync::Arc, time::Duration};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSource, CompletionSourceConfig, CompletionSourceResult, CompletionSourceSession,
    PickedCompletion, completion_sources_at, picked_completion,
};
use codemirror_languages::language::{
    css::utf16::{css_completion_source, css_completion_support},
    html::{
        HtmlAttributeSpec as Attr, HtmlCompletionConfig, HtmlOptions, HtmlTagSpec as Tag,
        auto_close_tag_input_utf16, html_language, html_syntax_utf16,
        utf16::{
            html_completion_source, html_completion_source_with, html_completion_support,
            html_extension_with,
        },
    },
};
use codemirror_state::utf16::{
    EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};

fn configured() -> CompletionSource {
    let panel = String::from("x-panel");
    html_completion_source_with(HtmlCompletionConfig {
        extra_tags: &[
            Tag {
                attributes: &[Attr::new("replacement", None)],
                children: Some(&["x-row"]),
                ..Tag::new("article")
            },
            Tag {
                name: &panel,
                attributes: &[
                    Attr::new("tone", Some(&["local"])),
                    Attr::new("dir", Some(&["local"])),
                    Attr::new("mode", Some(&["local-mode"])),
                    Attr::new("custom", Some(&["café", "𐐀"])),
                    Attr::new("empty", Some(&["local-empty"])),
                    Attr::new("bare", None),
                    Attr::new("10", None),
                    Attr::new("2", None),
                ],
                children: Some(&["x-row", "MixedKid", "x-row"]),
                global_attrs: false,
            },
            Tag {
                attributes: &[
                    Attr::new("tone", Some(&["row"])),
                    Attr::new("title", Some(&["local-title"])),
                ],
                ..Tag::new("x-row")
            },
            Tag {
                children: Some(&[]),
                global_attrs: false,
                ..Tag::new("x-none")
            },
            Tag::new("MixedKid"),
            Tag::new("100"),
            Tag::new("9"),
            Tag::new("01"),
        ],
        extra_global_attributes: &[
            Attr::new("tone", Some(&["global", "𐐀"])),
            Attr::new("empty", Some(&[])),
            Attr::new("mode", None),
            Attr::new("title", Some(&["global-title"])),
            Attr::new("8", None),
            Attr::new("3", None),
        ],
    })
}

fn option(item: &PickedCompletion) -> Value {
    assert!(item.display_label.is_none());
    assert!(item.sort_text.is_none());
    assert!(item.detail.is_none());
    assert!(item.info.is_none());
    assert!(item.section.is_none());
    json!([
        item.label,
        String::from_utf16(item.kind.as_deref().unwrap()).unwrap(),
        item.insert,
        item.boost,
    ])
}

fn encoded(
    result: Option<CompletionSourceResult>,
    state: &EditorState,
    samples: &[Vec<u16>],
) -> Value {
    let Some(result) = result else {
        return Value::Null;
    };
    assert!(result.filter);
    let validity = result.valid_for.as_ref().map(|valid| {
        samples
            .iter()
            .map(|sample| valid(sample, 0..sample.len(), state))
            .collect::<Vec<_>>()
    });
    json!([
        result.from,
        result.to,
        result
            .options
            .iter()
            .map(|item| option(item))
            .collect::<Vec<_>>(),
        validity
    ])
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/html_completion_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}

fn doc(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn lines(text: &Text) -> Value {
    json!(text.to_lines())
}

fn parser(mode: &str) -> Extension {
    let language = html_language();
    match mode {
        "css" => language.with_css_mounts(),
        "selfClosing" | "noMatch" => language.configure(
            Some(HtmlOptions {
                self_closing_tags: mode == "selfClosing",
                match_closing_tags: mode != "noMatch",
            }),
            None,
        ),
        _ => language.clone(),
    }
    .utf16_extension()
}

fn state(doc: &Text, pos: usize, separator: &[u16], extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(pos, pos),
        Extension::group([StateConfig::new(separator, false).into(), extensions]),
    )
    .unwrap()
}

#[test]
fn full_ordered_results_and_validity_match_fresh_oracle() {
    let metadata = rows().find(|row| row["kind"] == "metadata").unwrap();
    let samples: Vec<Vec<u16>> = serde_json::from_value(metadata["samples"].clone()).unwrap();
    let configured = configured();
    for row in rows().filter(|row| row["kind"] == "queries") {
        let mode = row["mode"].as_str().unwrap();
        let source = if mode == "configured" {
            &configured
        } else {
            html_completion_source()
        };
        let document = doc(&row["lines"]);
        let separator: Vec<_> = serde_json::from_value(row["separator"].clone()).unwrap();
        for query in row["queries"].as_array().unwrap() {
            let pos = at(&query[0]);
            let state = state(&document, pos, &separator, parser(mode));
            for (explicit, index) in [(false, 1), (true, 2)] {
                let mut expected = query[index].clone();
                if !expected.is_null() {
                    expected[2] = metadata["options"][at(&expected[2])].clone();
                }
                let got = encoded(source(&state, pos, explicit).unwrap(), &state, &samples);
                if got != expected {
                    // Print short evidence for large lists, but compare every option.
                    let summarize = |value: &Value| match value[2].as_array() {
                        Some(options) => json!([
                            value[0],
                            value[1],
                            options.len(),
                            options.iter().rev().take(4).collect::<Vec<_>>(),
                            value[3]
                        ]),
                        None => value.clone(),
                    };
                    let mismatch = got[2]
                        .as_array()
                        .zip(expected[2].as_array())
                        .and_then(|(a, b)| a.iter().zip(b).enumerate().find(|(_, (a, b))| a != b));
                    panic!(
                        "{} at {pos}, explicit {explicit}: got {}, expected {}; first differing item {mismatch:?}",
                        row["name"],
                        summarize(&got),
                        summarize(&expected)
                    );
                }
            }
        }
    }
}

#[test]
fn optional_source_is_separate_from_parser_and_css_data() {
    let row = rows().find(|row| row["kind"] == "routing").unwrap();
    let doc = doc(&row["lines"]);
    let positions = row["positions"].as_array().unwrap();
    let html = html_completion_source();
    let css = css_completion_source();
    let host_at = at(&positions[0]);
    let css_at = at(&positions[2]);
    let support = Extension::group([
        html_completion_support(html.clone()),
        css_completion_support(),
    ]);
    let detached = state(&doc, host_at, &[], support.clone());
    assert!(
        completion_sources_at(&detached, host_at)
            .unwrap()
            .is_empty()
    );
    assert!(html(&detached, host_at, false).unwrap().is_none());
    let parser = parser("css");
    let bare = state(&doc, host_at, &[], parser.clone());
    assert!(html(&bare, host_at, false).unwrap().is_some());
    assert!(html(&bare, doc.len() + 1, true).unwrap().is_none());
    assert!(html(&bare, css_at, true).unwrap().is_none());
    let both = state(&doc, host_at, &[], Extension::group([parser, support]));
    for (key, state) in [("syntax", &bare), ("support", &detached), ("both", &both)] {
        let routes: Vec<Vec<_>> = positions
            .iter()
            .map(|pos| {
                completion_sources_at(state, at(pos))
                    .unwrap()
                    .iter()
                    .map(|source| {
                        if Arc::ptr_eq(source, html) {
                            "html"
                        } else if Arc::ptr_eq(source, css) {
                            "css"
                        } else {
                            panic!("unexpected source")
                        }
                    })
                    .collect()
            })
            .collect();
        assert_eq!(json!(routes), row[key], "{key}");
    }
    assert!(css(&both, host_at, true).unwrap().is_none());
    assert!(css(&both, css_at, true).unwrap().is_some());
    assert!(html(&both, css_at, true).unwrap().is_none());
}

#[test]
fn source_registration_and_tag_input_can_be_installed_independently() {
    let doc = Text::from_units(&[b'<' as u16, b'p' as u16]).unwrap();
    let typed = Text::from_units(&[b'>' as u16]).unwrap();
    let pos = doc.len();
    for (extension, registered, expected) in [
        (
            html_completion_support(html_completion_source().clone()),
            true,
            "<p>",
        ),
        (auto_close_tag_input_utf16(), false, "<p></p>"),
    ] {
        let state = state(
            &doc,
            pos,
            &[],
            Extension::group([parser("host"), extension]),
        );
        assert_eq!(
            completion_sources_at(&state, pos).unwrap().len(),
            usize::from(registered)
        );
        let mut view = EditorView::new(state);
        view.apply_input(pos..pos, &typed, None).unwrap().unwrap();
        assert_eq!(
            view.state().text().to_units(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
    }
}

#[test]
fn configured_bundle_keeps_the_source_when_input_closing_is_disabled() {
    let language = html_language().with_stock_mounts();
    let source = configured();
    let doc = Text::from_units(&"<x-panel".encode_utf16().collect::<Vec<_>>()).unwrap();
    let pos = doc.len();
    let typed = Text::from_units(&[b'>' as u16]).unwrap();
    let state = state(
        &doc,
        pos,
        &[],
        html_extension_with(&language, source.clone(), false),
    );
    let registered = completion_sources_at(&state, pos).unwrap();
    assert_eq!(registered.len(), 1);
    assert!(Arc::ptr_eq(&registered[0], &source));
    let mut view = EditorView::new(state);
    view.apply_input(pos..pos, &typed, None).unwrap().unwrap();
    assert_eq!(
        String::from_utf16(&view.state().text().to_units()).unwrap(),
        "<x-panel>"
    );
}

#[test]
fn registered_session_picks_match_pinned_commands() {
    let configured = configured();
    for row in rows().filter(|row| row["kind"] == "pick") {
        let name = &row["name"];
        let mode = row["mode"].as_str().unwrap();
        let source = if mode == "configured" {
            &configured
        } else {
            html_completion_source()
        };
        let document = doc(&row["lines"]);
        let pos = at(&row["pos"]);
        let state = state(
            &document,
            pos,
            &[],
            Extension::group([parser(mode), html_completion_support(source.clone())]),
        );
        let before = html_syntax_utf16(&state).unwrap().unwrap();
        let mut session =
            CompletionSourceSession::new(&state, CompletionSourceConfig::default(), |a, b| {
                a.label.cmp(b.label)
            })
            .unwrap();
        assert!(session.start_completion(Duration::ZERO));
        assert!(session.poll(session.deadline().unwrap()).unwrap());
        let ready = session.ready().expect("open completion list");
        let picked = ready
            .rows()
            .iter()
            .find(|item| option(&item.item) == row["item"])
            .unwrap_or_else(|| panic!("{name}: no matching item"));
        let applied = ready
            .accept(&state, picked)
            .unwrap()
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            applied.annotation(picked_completion()),
            Some(picked.item.as_ref())
        );
        assert!(applied.is_user_event("input.complete") && applied.scroll_into_view);
        assert_eq!(lines(applied.state.text()), row["after"], "{name}");
        assert_eq!(
            json!(applied.state.selection().main().head()),
            row["caret"],
            "{name}"
        );
        assert_eq!(
            lines(before.text()),
            row["lines"],
            "{name}: original snapshot"
        );
    }
}
