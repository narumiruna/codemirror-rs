use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, Extension, Transaction,
    language::{
        html::{HtmlBase, HtmlEmbeddedLanguage, HtmlMountParser},
        json::JsonDocument,
    },
    language_data::{
        NativeSyntax, PhpBase, PhpSupportConfig, ScriptCompletionSource,
        attached_language_snapshot, php_configured, php_language_extension,
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn extension(mode: &str) -> Extension {
    let mut config = PhpSupportConfig::default();
    match mode {
        "bare" => return php_language_extension(),
        "stock" => (),
        "plain" => config.plain = true,
        "no base" => config.base = PhpBase::None,
        "plain with no base" => {
            config = PhpSupportConfig {
                plain: true,
                base: PhpBase::None,
            }
        }
        "custom base" => {
            let mut base = HtmlBase::default().with_body(
                "script",
                |attrs| attrs.get("mode") == Some(&"json"),
                HtmlMountParser::new("custom-json", JsonDocument::parse),
            );
            base.options.self_closing_tags = true;
            config.base = PhpBase::Html(base);
        }
        _ => panic!("unknown PHP mode {mode}"),
    }
    php_configured(config)
}

fn inspect(state: &EditorState) -> Value {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Php(doc) = snapshot.syntax() else {
        panic!("expected PHP");
    };
    assert_eq!(doc.text(), state.text());
    let mut overlay = Vec::new();
    let mut html = Vec::new();
    if let Some(view) = doc.html() {
        let host = view.document();
        overlay.extend(
            view.source_ranges(0..host.text().len())
                .unwrap()
                .into_iter()
                .map(|span| (span.start, span.end)),
        );
        let marks = host.nodes().filter_map(|node| {
            let name = node.kind().name();
            matches!(name, "SelfClosingTag" | "MismatchedCloseTag").then(|| (name, node.range()))
        });
        let custom = host.mounts().iter().filter_map(|mount| {
            if let HtmlEmbeddedLanguage::Custom(name) = mount.language() {
                Some((name, mount.range()))
            } else {
                None
            }
        });
        for (name, span) in marks.chain(custom) {
            let source = view.source_ranges(span).unwrap();
            assert_eq!(source.len(), 1);
            html.push((name, source[0].start, source[0].end));
        }
        html.sort_by_key(|entry| entry.1);
    }
    let sources = state
        .language_data_at::<ScriptCompletionSource>(
            "autocomplete",
            if state.text().as_str().starts_with("<main") {
                3
            } else {
                2
            },
            Assoc::Before,
        )
        .len();
    json!({"root": doc.root().name(), "html": html, "overlay": overlay, "sources": sources})
}

#[test]
fn attached_php_modes_preserve_pinned_parser_support_and_reparse_behavior() {
    for row in include_str!("fixtures/php_configured_attachment.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(row).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let ext = extension(mode);
        let mut state =
            EditorState::with_extensions(row["doc"].as_str().unwrap(), ext.clone()).unwrap();
        let retained = state.clone();
        let snapshot = attached_language_snapshot(&state).unwrap();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(1, 1)))
            .unwrap();
        assert!(Arc::ptr_eq(
            &snapshot,
            &attached_language_snapshot(&state).unwrap()
        ));
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        state
            .update(Transaction::new(
                ChangeSet::single(Change::new(from..to, insert)).unwrap(),
            ))
            .unwrap();
        assert_eq!(state.text().as_str(), row["edited"].as_str().unwrap());
        assert_eq!(inspect(&state), row["after"], "{mode}: edited");
        assert_eq!(inspect(&retained), row["before"], "{mode}: retained");
        let mut entry = EditorState::with_extensions("<section", ext).unwrap();
        entry.set_selection(EditorSelection::single(8, 8)).unwrap();
        let mut view = EditorView::new(entry);
        view.apply_headless_input(8..8, ">", |state| state.replace_selection_parsed(">"), ())
            .unwrap();
        assert_eq!(
            view.state().text().as_str(),
            row["input"].as_str().unwrap(),
            "{mode}: input"
        );
    }
}
