use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Transaction,
    language::{
        html::{HtmlBase, HtmlEmbeddedLanguage, HtmlMountParser},
        json::JsonDocument,
    },
    language_data::{
        NativeSyntax, angular_with_html_base, attached_language_snapshot, html_with_base,
        jinja_with_html_base, liquid_with_html_base, vue_with_html_base,
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn base_extension(mode: &str, close: bool) -> Extension {
    let parser = |label| HtmlMountParser::new(label, JsonDocument::parse);
    let mut base = HtmlBase::default()
        .with_body(
            "script",
            |a| a.get("mode") == Some(&"json"),
            parser("script"),
        )
        .with_body("x-data", |_| true, parser("body"))
        .with_attribute("data-json", Some("x-data"), parser("scoped"))
        .with_attribute("data-json", None, parser("global"));
    base.auto_close_tags = close;
    match mode {
        "html" => html_with_base(base),
        "angular" => angular_with_html_base(base),
        "vue" => vue_with_html_base(base),
        "jinja" => jinja_with_html_base(base),
        "liquid" => liquid_with_html_base(base),
        _ => panic!("unknown mode {mode}"),
    }
}

fn routes(state: &EditorState) -> Value {
    let snapshot = attached_language_snapshot(state).unwrap();
    let html = match snapshot.syntax() {
        NativeSyntax::Html(doc) => doc,
        NativeSyntax::Angular(doc) => doc.html(),
        NativeSyntax::Vue(doc) => doc.host(),
        NativeSyntax::Jinja(doc) => doc.html().unwrap().document(),
        NativeSyntax::Liquid(doc) => doc.html().unwrap().document(),
        _ => panic!("expected an HTML-based document"),
    };
    let mut matched = Vec::new();
    for mount in html.mounts() {
        let HtmlEmbeddedLanguage::Custom(label) = mount.language() else {
            continue;
        };
        let range = mount.range();
        let source = match snapshot.syntax() {
            NativeSyntax::Jinja(doc) => doc.html().unwrap().source_ranges(range).unwrap(),
            NativeSyntax::Liquid(doc) => {
                doc.html().unwrap().source_ranges(range).unwrap().collect()
            }
            _ => vec![range],
        };
        assert_eq!(source.len(), 1, "{label}");
        let range = source[0].clone();
        let input = &state.text().as_str()[range.clone()];
        let codemirror_rs::language::html::HtmlEmbeddedDocument::Custom(child) = mount.document()
        else {
            panic!("expected custom tree")
        };
        assert_eq!(
            child
                .downcast_ref::<JsonDocument>()
                .unwrap()
                .text()
                .as_str(),
            input,
            "{label}"
        );
        matched.push((label, range.start, range.end));
    }
    matched.sort_by_key(|entry| entry.1);
    json!(matched)
}

fn type_tag(state: EditorState) -> String {
    let mut view = EditorView::<()>::new(state);
    view.apply_headless_input(
        5..5,
        ">",
        |_| {
            Ok(Transaction::new(ChangeSet::single(Change::new(5..5, ">"))?)
                .with_selection(EditorSelection::single(6, 6)))
        },
        (),
    )
    .unwrap();
    view.state().text().to_string()
}

#[test]
fn configured_routes_and_tag_input_survive_state_edits() {
    for line in include_str!("fixtures/html_base_attachment.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let slot = Compartment::new();
        let ext = base_extension(mode, true);
        let mut state =
            EditorState::with_extensions(row["doc"].as_str().unwrap(), slot.of(ext.clone()))
                .unwrap();
        let retained = state.clone();
        let snapshot = attached_language_snapshot(&state).unwrap();
        assert_eq!(routes(&state), row["before"]["routes"], "{mode}: initial");
        state
            .update(Transaction::default().with_selection(EditorSelection::single(3, 3)))
            .unwrap();
        assert!(
            Arc::ptr_eq(&snapshot, &attached_language_snapshot(&state).unwrap()),
            "{mode}: selection"
        );
        for step in row["steps"].as_array().unwrap() {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(step["edit"].clone()).unwrap();
            state
                .update(Transaction::new(
                    ChangeSet::single(Change::new(from..to, insert)).unwrap(),
                ))
                .unwrap();
            assert_eq!(routes(&state), step["routes"], "{mode}: edit");
        }
        assert_eq!(
            routes(&retained),
            row["before"]["routes"],
            "{mode}: retained"
        );
        let mut entry = EditorState::with_extensions("<span", slot.of(ext)).unwrap();
        entry
            .update(Transaction::default().with_selection(EditorSelection::single(5, 5)))
            .unwrap();
        let before = type_tag(entry.clone());
        entry
            .update(
                Transaction::default()
                    .with_effects([slot.reconfigure(base_extension(mode, false))]),
            )
            .unwrap();
        assert_eq!(
            json!([before, type_tag(entry)]),
            row["input"],
            "{mode}: input"
        );
    }
}
