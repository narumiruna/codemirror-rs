use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorSelection, EditorState, Extension, Transaction,
    language::html::{HtmlBase, HtmlOptions},
    language_data::{
        CloseBracketData, NativeSyntax, ScriptCompletionSource, angular_extension,
        angular_language_extension, angular_with_html_options, attached_language_snapshot,
        vue_extension, vue_language_extension, vue_with_html_base,
    },
    view::EditorView,
};
use serde_json::{Value, json};

fn extension(mode: &str) -> Extension {
    match mode {
        "angular-language" => angular_language_extension(),
        "angular-support" => angular_extension(),
        "angular-base" => angular_with_html_options(HtmlOptions {
            match_closing_tags: false,
            self_closing_tags: true,
        }),
        "angular-plain-base" => angular_with_html_options(HtmlOptions::default()),
        "vue-language" => vue_language_extension(),
        "vue-support" => vue_extension(),
        "vue-base" => {
            let mut base = HtmlBase::default();
            base.options.match_closing_tags = false;
            vue_with_html_base(base)
        }
        _ => panic!("unknown mode {mode}"),
    }
}

fn inspect(state: &EditorState) -> Value {
    let snapshot = attached_language_snapshot(state).unwrap();
    let mut nodes = Vec::new();
    let html = match snapshot.syntax() {
        NativeSyntax::Angular(doc) => {
            for script in doc.regions().iter().flat_map(|region| region.scripts()) {
                let r = script.range();
                nodes.push((r.start, r.end, script.document().root().kind().name()));
            }
            doc.html()
        }
        NativeSyntax::Vue(doc) => {
            for expr in doc.expressions() {
                let r = expr.range();
                nodes.push((r.start, r.end, expr.document().root().kind().name()));
            }
            doc.host()
        }
        _ => panic!("not a template attachment"),
    };
    nodes.extend(html.nodes().filter_map(|node| {
        let name = node.kind().name();
        let r = node.range();
        matches!(name, "SelfClosingTag" | "CloseTag" | "MismatchedCloseTag")
            .then_some((r.start, r.end, name))
    }));
    nodes.sort_by_key(|&(from, _, _)| from);
    let nodes: Vec<_> = nodes
        .into_iter()
        .map(|(from, to, name)| json!([name, from, to]))
        .collect();
    let scope = |at| {
        let sources =
            state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::After);
        let brackets =
            state.language_data_at::<CloseBracketData>("closeBrackets", at, Assoc::After);
        json!({"sources": sources.len(), "brackets": brackets.iter().map(|item| item.brackets).collect::<Vec<_>>()})
    };
    let mounted = state.text().as_str().find("name").unwrap() + 1;
    json!({"nodes": nodes, "host": scope(0), "mounted": scope(mounted)})
}

#[test]
fn bare_and_support_template_attachments_keep_pinned_options_and_input() {
    for line in include_str!("fixtures/template_language_extensions.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let ext = extension(mode);
        let mut state =
            EditorState::with_extensions(row["doc"].as_str().unwrap(), ext.clone()).unwrap();
        let retained = state.clone();
        assert_eq!(inspect(&state), row["before"], "{mode}");
        let snapshot = attached_language_snapshot(&state).unwrap();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(1, 1)))
            .unwrap_err();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(3, 3)))
            .unwrap();
        assert!(Arc::ptr_eq(
            &snapshot,
            &attached_language_snapshot(&state).unwrap()
        ));
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
        state.update(Transaction::new(changes)).unwrap();
        assert_eq!(state.text().as_str(), row["edited"].as_str().unwrap());
        assert_eq!(inspect(&state), row["after"], "{mode}");
        assert_eq!(inspect(&retained), row["before"], "{mode}: retained");

        let mut view = EditorView::<()>::new(EditorState::with_extensions("<span", ext).unwrap());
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
        assert_eq!(
            json!([
                view.state().text().as_str(),
                view.state().selection().main().head()
            ]),
            row["input"],
            "{mode}"
        );
    }
}
