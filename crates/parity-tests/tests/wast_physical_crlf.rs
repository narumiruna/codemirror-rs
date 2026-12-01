use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{HighlightSpan, IndentOptions, get_indentation, lezer::SyntaxNode},
    language_data::{NativeSyntax, attached_language_snapshot, wast_language},
    view::{EditorView, WastViewportExt},
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/wast_physical_crlf.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn policy(row: &Value) -> Extension {
    row["separator"]
        .as_str()
        .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()))
}

fn edit(row: &Value) -> Transaction {
    let (from, to, insert): (usize, usize, String) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap())
}

fn comments<'a>(spans: impl IntoIterator<Item = HighlightSpan<'a>>) -> Vec<[usize; 2]> {
    spans
        .into_iter()
        .filter(|span| span.tags.iter().any(|tag| tag.name() == "lineComment"))
        .map(|span| [span.range.start, span.range.end])
        .collect()
}

fn check_sync(state: &EditorState, expected: &Value, label: &str) {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Wast(doc) = snapshot.syntax() else {
        panic!("expected WAST attachment");
    };
    let nodes: Vec<_> = doc
        .nodes()
        .map(|n| json!([n.kind().name(), n.range().start, n.range().end]))
        .collect();
    assert_eq!(json!(nodes), expected["nodes"], "{label}: tree");
    let actual = comments(doc.highlights(0..state.text().len()).unwrap());
    assert_eq!(
        json!(actual),
        expected["comments"],
        "{label}: comment marks"
    );
}

fn check_view(view: &mut EditorView<()>, expected: &Value, label: &str) {
    let len = view.state().text().len();
    assert!(view.force_wast_parsing(len, 20_000).unwrap());
    let output = view.wast_syntax_tree(len).unwrap();
    assert!(output.complete);
    assert_eq!(output.parsed_to, len);
    let mut nodes = Vec::new();
    fn walk(node: SyntaxNode<'_>, result: &mut Vec<Value>) {
        let range = node.range();
        result.push(json!([node.name(), range.start, range.end]));
        for child in node.children() {
            walk(child, result);
        }
    }
    walk(output.tree.root(), &mut nodes);
    assert_eq!(json!(nodes), expected["nodes"], "{label}: tree");
    let actual = comments(view.wast_viewport_highlights(0..len).unwrap());
    assert_eq!(
        json!(actual),
        expected["comments"],
        "{label}: comment marks"
    );
    let split = view.state().text().as_str().find("\r\n").unwrap() + 1;
    assert_eq!(
        get_indentation(view.state(), split, IndentOptions::default(), None).unwrap(),
        None
    );
}

#[test]
fn synchronous_wast_uses_cr_as_syntax_content_when_explicit_lf_splits_crlf() {
    for row in cases() {
        for strict in [false, true] {
            let extension = wast_language().configure(Some(strict), None).extension();
            let mut state = EditorState::with_extensions(
                row["source"].as_str().unwrap(),
                Extension::group([extension, policy(&row)]),
            )
            .unwrap();
            let label = format!("{} {} strict={strict}", row["name"], row["separator"]);
            let retained = state.clone();
            check_sync(&state, &row["before"], &label);
            state.update(edit(&row)).unwrap();
            check_sync(&state, &row["after"], &label);
            check_sync(&retained, &row["before"], &label);
            assert_eq!(state.text().as_str(), row["edited"]);
            assert_eq!(retained.text().as_str(), row["source"]);
        }
    }
}

#[test]
fn wast_viewport_publishes_original_comment_ranges_without_changing_editor_geometry() {
    for row in cases() {
        for strict in [false, true] {
            let extension = wast_language()
                .configure(Some(strict), None)
                .viewport_extension()
                .unwrap();
            let state = EditorState::with_extensions(
                row["source"].as_str().unwrap(),
                Extension::group([extension, policy(&row)]),
            )
            .unwrap();
            let label = format!("{} {} strict={strict}", row["name"], row["separator"]);
            let mut view = EditorView::new(state);
            check_view(&mut view, &row["before"], &label);
            view.update(edit(&row), (), |_| (None, ())).unwrap();
            check_view(&mut view, &row["after"], &label);
            assert_eq!(view.state().text().as_str(), row["edited"]);
        }
    }
}
