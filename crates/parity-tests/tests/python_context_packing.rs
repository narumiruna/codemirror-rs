use codemirror_rs::{
    language::{
        lezer::SyntaxTree,
        python::{python_language, python_syntax_utf16},
    },
    utf16::{EditorSelection, EditorState, TextInput},
};
use serde_json::{Value, json};

#[test]
fn python_keeps_named_layout_with_context_markers() {
    for strict in [false, true] {
        check_context_packing(strict);
    }
}

fn check_context_packing(strict: bool) {
    let language = python_language().configure(Some(strict), None);
    for line in include_str!("fixtures/python_context_packing.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let depth = row["depth"].as_u64().unwrap() as usize;
        let fill = row["fill"].as_u64().unwrap() as usize;
        let source = format!(
            "{}{}{}{}",
            row["prefix"].as_str().unwrap(),
            "-".repeat(depth),
            "9".repeat(fill),
            row["suffix"].as_str().unwrap(),
        );
        let units = source.encode_utf16().collect::<Vec<_>>();
        let expected = json!([row["nodes"], row["packed"], row["hash"]]);
        let raw = language
            .parse_utf16(&units)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(layout(&raw), expected, "raw strict={strict}: {name}");
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        let attached = python_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(layout(attached.tree()), expected, "attached: {name}");
    }
}

fn layout(tree: &SyntaxTree) -> Value {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    let mut packed = 0;
    while let Some((depth, node)) = pending.pop() {
        let span = node.range();
        rows.push((
            depth,
            node.term(),
            node.name(),
            span.start,
            span.end,
            node.is_packed(),
        ));
        packed += usize::from(node.is_packed());
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    let hash = serde_json::to_vec(&rows)
        .unwrap()
        .into_iter()
        .fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    json!([rows.len(), packed, format!("{hash:016x}")])
}
