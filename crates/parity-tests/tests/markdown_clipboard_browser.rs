use std::sync::{Arc, Mutex};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Compartment, EditorSelection, EditorState, Extension,
    LINE_SEPARATOR, READ_ONLY, SelectionRange, Transaction,
    language::markdown::{
        MarkdownCodeLanguages, MarkdownConfig, MarkdownParserConfig, markdown,
        markdown_with_parser, plan_markdown_paste,
    },
    language_data::NativeLanguage,
    view::{ClipboardLinewiseMemory, EditorView, clipboard_input_filter, plan_clipboard_paste},
};
use serde_json::{Value, json};

const FILTERED: &str = "https://filtered.test/";
const TRACE: &str = include_str!("fixtures/markdown_clipboard_browser.jsonl");

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn markdown_extension(mode: &str) -> Extension {
    if mode == "removed" {
        return Extension::default();
    }
    markdown_with_parser(
        MarkdownConfig {
            paste_url_as_link: mode == "enabled",
            ..MarkdownConfig::default()
        },
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Resolve(Arc::new(|name| {
                (name == "json").then_some(NativeLanguage::Json)
            }))),
            ..MarkdownParserConfig::default()
        },
    )
}

#[test]
fn clipboard_dispatch_matches_the_pinned_browser() {
    let rows: Vec<Value> = TRACE
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for group in rows.chunk_by(|a, b| a["name"] == b["name"]) {
        let first = &group[0];
        let slot = Compartment::new();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&calls);
        let selection = EditorSelection::new(
            first["selection"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| SelectionRange::new(offset(&pair[0]), offset(&pair[1])))
                .collect(),
            offset(&first["main"]),
        )
        .unwrap();
        let mut state = EditorState::create(
            first["doc"].as_str().unwrap(),
            Some(selection.clone()),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                first["separator"]
                    .as_str()
                    .map_or_else(Extension::default, |separator| {
                        LINE_SEPARATOR.of(separator.to_owned())
                    }),
                slot.of(markdown_extension("enabled")),
                clipboard_input_filter(move |text, _| {
                    seen.lock().unwrap().push(text);
                    FILTERED.to_owned()
                }),
            ]),
        )
        .unwrap();
        for row in group {
            let mode = row["mode"].as_str().unwrap();
            let context = format!("{} ({mode})", row["name"]);
            let before = state.clone();
            state
                .update(
                    Transaction::default()
                        .with_effects([slot.reconfigure(markdown_extension(mode))]),
                )
                .unwrap();
            assert_eq!(state.text(), before.text(), "{context}");
            assert_eq!(state.selection(), &selection, "{context}");
            let clipboard = row["clip"].as_str().unwrap();
            let direct = plan_markdown_paste(&state, clipboard).unwrap();
            let plan = plan_clipboard_paste(&state, clipboard, &ClipboardLinewiseMemory::default())
                .unwrap()
                .unwrap();
            let changes = |tr: &Transaction| {
                tr.changes()
                    .changes()
                    .map(|(r, text)| json!([r.start, r.end, text]))
                    .collect::<Vec<_>>()
            };
            assert_eq!(json!(*calls.lock().unwrap()), row["filters"], "{context}");
            calls.lock().unwrap().clear();
            assert_eq!(
                direct.is_some(),
                row["filters"].as_array().unwrap().is_empty(),
                "{context}"
            );
            if let Some(direct) = &direct {
                assert_eq!(changes(direct), changes(&plan), "{context}");
                assert!(plan.selection().is_none(), "{context}");
            }
            assert_eq!(json!(changes(&plan)), row["changes"], "{context}");
            assert_eq!(json!(plan.user_event()), row["event"], "{context}");
            assert_eq!(json!(plan.scroll_into_view()), row["scroll"], "{context}");
            let mut view = EditorView::new(state.clone());
            view.update(plan, (), |_| (None, ())).unwrap();
            let after = view.state();
            let ranges: Vec<_> = after
                .selection()
                .ranges()
                .iter()
                .map(|range| [range.anchor(), range.head()])
                .collect();
            assert_eq!(after.text().as_str(), row["output"], "{context}");
            assert_eq!(
                json!(after.slice_doc(0..after.text().len())),
                row["serialized"],
                "{context}"
            );
            assert_eq!(json!(ranges), row["ranges"], "{context}");
            assert_eq!(
                json!(after.selection().main_index()),
                row["outputMain"],
                "{context}"
            );
            assert_eq!(view.undo_depth(), 1, "{context}");
            assert!(view.undo().is_some(), "{context}");
            assert_eq!(view.state().text(), state.text(), "{context}");
            assert_eq!(view.state().selection(), &selection, "{context}");
        }
    }
}

#[test]
fn native_read_only_clipboard_does_not_invoke_the_input_filter() {
    let state = EditorState::create(
        "選択",
        Some(EditorSelection::single(0, "選択".len())),
        Extension::group([
            markdown(MarkdownConfig::default()),
            READ_ONLY.of(true),
            clipboard_input_filter(|_, _| panic!("read-only paste must not run input filters")),
        ]),
    )
    .unwrap();
    assert!(
        plan_clipboard_paste(
            &state,
            "https://example.test/",
            &ClipboardLinewiseMemory::default()
        )
        .unwrap()
        .is_none()
    );
}
