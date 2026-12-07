use codemirror_languages::{language::wast::wast_syntax_utf16, language_data::wast_language};
use codemirror_state::utf16::{Change, ChangeSet, EditorSelection, EditorState, Text, TextInput};
use codemirror_syntax::{SyntaxNode, SyntaxTree};
use serde_json::{Value, json};

fn apps(tree: &SyntaxTree) -> Vec<SyntaxNode<'_>> {
    tree.root()
        .children()
        .filter(|node| node.name() == "App" && node.children().any(|n| n.name() == "String"))
        .collect()
}
fn rows(tree: &SyntaxTree) -> Value {
    let mut stack = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((d, n)) = stack.pop() {
        let r = n.range();
        rows.push([
            d,
            usize::from(n.term()),
            r.start,
            r.end,
            usize::from(n.is_packed()),
        ]);
        stack.extend(n.children().rev().map(|c| (d + 1, c)));
    }
    json!(rows)
}
#[test]
fn multiple_apps_retain_the_pinned_records_after_a_single_edit_batch() {
    let pad = " ".repeat(50);
    let sep = format!("{pad}(sep){pad}");
    let forms = [4097, 1200, 4099].map(|n| format!("(func \"{}🦀\")", "x".repeat(n)));
    let doc = format!("x{sep}{}{sep}x", forms.join(&format!("{sep}x{sep}")));
    let units = doc.encode_utf16().collect::<Vec<_>>();
    for line in include_str!("fixtures/wast_multi_fragment.jsonl").lines() {
        let pin: Value = serde_json::from_str(line).unwrap();
        let language = wast_language().configure(pin["strict"].as_bool(), None);
        let seed = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        let seed_tree = wast_syntax_utf16(&seed).unwrap().unwrap();
        let changes = ChangeSet::of(
            units.len(),
            pin["edits"].as_array().unwrap().iter().map(|e| {
                Change::new(
                    e["from"].as_u64().unwrap() as usize..e["to"].as_u64().unwrap() as usize,
                    Text::from_units(
                        &e["insert"]
                            .as_str()
                            .unwrap()
                            .encode_utf16()
                            .collect::<Vec<_>>(),
                    )
                    .unwrap(),
                )
            }),
        )
        .unwrap();
        let next = seed.update(&changes, None).unwrap().state;
        let warm = wast_syntax_utf16(&next).unwrap().unwrap();
        assert_eq!(rows(warm.tree().raw()), pin["rows"]);
        let shared = apps(warm.tree().raw())
            .into_iter()
            .zip(apps(seed_tree.tree().raw()))
            .map(|(a, b)| a.shares_record(b))
            .collect::<Vec<_>>();
        assert_eq!(
            json!(shared),
            pin["kept"],
            "strict={} touch={}",
            pin["strict"],
            pin["touch"]
        );
        assert!(std::sync::Arc::ptr_eq(
            &seed_tree,
            &wast_syntax_utf16(&seed).unwrap().unwrap()
        ));
    }
}
