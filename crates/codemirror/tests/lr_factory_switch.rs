use codemirror_rs::{
    language::{
        json::{JsonUnitViewport, json_extension_utf16, json_syntax_utf16},
        lezer::SyntaxTree,
        rust::{RustUnitViewport, rust_extension_utf16, rust_syntax_utf16},
    },
    language_data::{json_language, rust_language},
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use std::sync::Arc;

fn sample(tree: &SyntaxTree, physical: bool) -> String {
    let mut nodes = vec![tree.root()];
    let mut count = 0;
    let mut named = 2166136261u32;
    let mut hash = named;
    while let Some(n) = nodes.pop() {
        let r = n.range();
        for x in [usize::from(n.term()), r.start, r.end] {
            named = (named ^ x as u32).wrapping_mul(16777619);
            hash = (hash ^ x as u32).wrapping_mul(16777619);
        }
        hash = (hash ^ u32::from(n.is_packed())).wrapping_mul(16777619);
        count += 1;
        nodes.extend(n.children().rev());
    }
    let row = format!(
        "{}\t{}\t{count}\t{named}",
        tree.root().name(),
        tree.root().range().end
    );
    if physical {
        format!("{row}\t{hash}")
    } else {
        row
    }
}

#[test]
fn stock_factory_change_does_not_reuse_another_languages_tree() {
    replay(rust_extension_utf16(), json_extension_utf16(), false);
    replay(
        rust_language().timed_viewport_extension_utf16(|| 0),
        json_language().timed_viewport_extension_utf16(|| 0),
        true,
    );
}

fn replay(rust: Extension, json: Extension, physical: bool) {
    let text = |s: &str| {
        s.encode_utf16()
            .map(|x| if x == 63 { 0xd800 } else { x })
            .collect::<Vec<_>>()
    };
    let first = text(&"fn f() {} // ?😀\n".repeat(360));
    let second = text(&("[\n".to_owned() + &"{\"k\":\"?😀\"},\n".repeat(370) + "null]"));
    let slot = Compartment::new();
    let start = EditorState::new_with_extensions(
        TextInput::Units(&first),
        EditorSelection::single(0, 0),
        slot.of(rust),
    )
    .unwrap();
    let retained = RustUnitViewport::default()
        .force(&start, first.len(), usize::MAX)
        .unwrap()
        .unwrap()
        .state;
    let r = rust_syntax_utf16(&retained).unwrap().unwrap();
    let next = retained
        .prepare_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: 0..first.len(),
                insert: TextInput::Units(&second),
            }])),
            effects: &[slot.reconfigure(json)],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(rust_syntax_utf16(&next).unwrap().is_none());
    let published = JsonUnitViewport::default()
        .force(&next, second.len(), usize::MAX)
        .unwrap()
        .unwrap()
        .state;
    let j = json_syntax_utf16(&published).unwrap().unwrap();
    assert!(Arc::ptr_eq(
        &r,
        &rust_syntax_utf16(&retained).unwrap().unwrap()
    ));
    let rows = [sample(r.tree(), physical), sample(j.tree(), physical)];
    assert!(
        rows.iter()
            .map(String::as_str)
            .eq(include_str!("fixtures/lr_factory_switch.tsv")
                .lines()
                .map(|row| if physical {
                    row
                } else {
                    row.rsplit_once('\t').unwrap().0
                })),
        "fixed clock={physical}: {rows:?}"
    );
}
