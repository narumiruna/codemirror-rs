use std::sync::Arc;

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Text,
    autocomplete::brackets::{close_brackets, insert_bracket},
    language::{json, lezer::SyntaxTree},
    language_data::json_language,
    utf16 as unit,
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/json_viewport_quote_prefix.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

fn string(tree: &SyntaxTree) -> Option<[usize; 2]> {
    let token = tree
        .root()
        .children()
        .next()?
        .children()
        .find(|node| node.name() == "String")?;
    let range = token.range();
    Some([range.start, range.end])
}

#[test]
fn quote_input_uses_the_published_tree_even_when_a_token_crosses_coverage() {
    for row in rows().filter(|row| row["unit"].is_null()) {
        let doc = row["doc"].as_str().unwrap();
        let pos = |key: &str| usize::try_from(row[key].as_u64().unwrap()).unwrap();
        let (head, cutoff) = (pos("head"), pos("cutoff"));
        let state = EditorState::create_from_text(
            Text::new(doc),
            Some(EditorSelection::single(head, head)),
            Extension::group([
                json_language().viewport_extension().unwrap(),
                close_brackets(),
            ]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        let capture = |view: &EditorView<()>| {
            let published = view.json_syntax_tree(0).unwrap();
            let quote = insert_bracket(view.state(), "\"").unwrap().map(|tr| {
                let changes: Vec<_> = tr
                    .changes()
                    .changes()
                    .map(|(range, insert)| json!([range.start, range.end, insert]))
                    .collect();
                json!([changes, tr.selection().unwrap().main().head()])
            });
            let available =
                [cutoff, cutoff + 1, doc.len()].map(|to| view.json_syntax_tree_available(to));
            json!({
                "treeEnd": published.tree.root().range().end,
                "string": string(&published.tree),
                "available": available,
                "quote": quote,
            })
        };
        let initial = view.json_syntax_tree(0).unwrap();
        assert_eq!(capture(&view), row["before"], "head {head}, before staging");
        let staged = view
            .ensure_json_syntax_tree(cutoff, 200_000)
            .unwrap()
            .unwrap();
        assert_eq!(staged.parsed_to, cutoff);
        assert!(string(&staged.tree).unwrap()[1] > cutoff);
        assert!(Arc::ptr_eq(&initial, &view.json_syntax_tree(0).unwrap()));
        assert_eq!(capture(&view), row["staged"], "head {head}, staged");
        assert!(view.force_json_parsing(cutoff, 0).unwrap());
        assert_eq!(
            capture(&view),
            row["partial"],
            "head {head}, partial publication"
        );
        assert!(view.force_json_parsing(doc.len(), 200_000).unwrap());
        assert_eq!(capture(&view), row["full"], "head {head}, full publication");
        assert_eq!(view.state().text().as_str(), doc);
    }
}

#[test]
fn lossless_quote_control_uses_its_published_prefix() {
    let row = rows().find(|row| row["unit"] == true).unwrap();
    let units: Vec<_> = row["doc"].as_str().unwrap().encode_utf16().collect();
    let state = unit::EditorState::new_with_extensions(
        unit::TextInput::Units(&units),
        unit::EditorSelection::single(1, 1),
        unit::Extension::group([
            json_language().viewport_extension_utf16(),
            unit::close_brackets::close_brackets(),
        ]),
    )
    .unwrap();
    let partial = json::JsonUnitViewport::default()
        .force(&state, 2, 100)
        .unwrap()
        .unwrap();
    let syntax = json::json_syntax_utf16(&partial.state).unwrap().unwrap();
    assert_eq!(syntax.parsed_to(), 2);
    assert_eq!(json!(string(syntax.tree())), row["string"]);
    let tr = unit::close_brackets::insert_bracket(&partial.state, &[34])
        .unwrap()
        .unwrap();
    assert_eq!(json!(tr.changes.to_json()), row["changes"]);
    assert_eq!(json!(tr.selection.unwrap().main().head()), row["head"]);
}
