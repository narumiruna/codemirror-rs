use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::{IndentOptions, fold::foldable_in_state, get_indentation},
    language_data::{NativeSyntax, attached_language_snapshot, wast_language},
    view::{EditorView, WastViewportExt},
};
use serde_json::{Value, json};

fn create(row: &Value, support: Extension) -> EditorState {
    if let Some(separator) = row["separator"].as_str() {
        return EditorState::create(
            row["source"].as_str().unwrap(),
            None,
            Extension::group([support, LINE_SEPARATOR.of(separator.into())]),
        )
        .unwrap();
    }
    let lines = row["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect::<Vec<_>>();
    EditorState::create_from_text(Text::from_lines(&lines), None, support).unwrap()
}

fn change(state: &EditorState, row: &Value) -> Transaction {
    let (from, to, insert): (usize, usize, String) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    Transaction::new(state.changes([(from..to, insert)]).unwrap())
}

fn check_lines(state: &EditorState, expected: &Value, label: &str) {
    assert_eq!(state.text().as_str(), expected["source"], "{label}");
    let lines = expected["lines"].as_array().unwrap();
    assert_eq!(state.text().line_count(), lines.len(), "{label}");
    for (i, values) in lines.iter().enumerate() {
        let (text, from, to, indent, fold): (
            String,
            usize,
            usize,
            Option<usize>,
            Option<[usize; 2]>,
        ) = serde_json::from_value(values.clone()).unwrap();
        let line = state.text().line(i + 1).unwrap();
        assert_eq!(
            (line.text, line.range),
            (text.as_str(), from..to),
            "{label}"
        );
        assert_eq!(
            get_indentation(state, from, IndentOptions::default(), None).unwrap(),
            indent,
            "{label}: indentation at {from}"
        );
        assert_eq!(
            foldable_in_state(state, from, to),
            fold.map(|[a, b]| a..b),
            "{label}: fold at {from}"
        );
    }
}

fn check_sync(state: &EditorState, expected: &Value, label: &str) {
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Wast(document) = snapshot.syntax() else {
        panic!("expected a WAST document");
    };
    let nodes: Vec<_> = document
        .nodes()
        .map(|node| json!([node.kind().name(), node.range().start, node.range().end]))
        .collect();
    assert_eq!(json!(nodes), expected["nodes"], "{label}: synchronous tree");
    assert_eq!(document.syntax_lines(), state.text(), "{label}: line view");
    check_lines(state, expected, label);
}

fn check_view(view: &mut EditorView<()>, expected: &Value, label: &str) {
    let len = view.state().text().len();
    assert!(view.force_wast_parsing(len, 20_000).unwrap(), "{label}");
    let output = view.wast_syntax_tree(len).unwrap();
    assert!(output.complete, "{label}");
    let mut nodes = Vec::new();
    let mut pending = vec![output.tree.root()];
    while let Some(node) = pending.pop() {
        nodes.push(json!([node.name(), node.range().start, node.range().end]));
        pending.extend(node.children().rev());
    }
    assert_eq!(json!(nodes), expected["nodes"], "{label}: viewport tree");
    check_lines(view.state(), expected, label);
}

#[test]
fn wast_uses_stored_line_boundaries_before_and_after_an_edit() {
    for row in include_str!("fixtures/wast_explicit_text_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        for strict in [false, true] {
            let label = format!("{} strict={strict}", row["name"]);
            let language = wast_language().configure(Some(strict), None);
            let mut state = create(&row, language.extension());
            check_sync(&state, &row["before"], &label);
            state.update(change(&state, &row)).unwrap();
            check_sync(&state, &row["after"], &label);

            let state = create(&row, language.viewport_extension().unwrap());
            let mut view = EditorView::new(state);
            check_view(&mut view, &row["before"], &label);
            view.update(change(view.state(), &row), (), |_| (None, ()))
                .unwrap();
            check_view(&mut view, &row["after"], &label);
        }
    }
}
