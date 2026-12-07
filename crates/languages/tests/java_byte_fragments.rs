use codemirror_languages::language_data::{NativeLanguage, java_language, viewport::LrViewportExt};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

#[test]
fn byte_viewport_reuses_normalized_units_and_publishes_original_byte_offsets() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/java_byte_fragments.jsonl")).unwrap();
    let line = row["line"].as_str().unwrap();
    let raw = line.replace('\n', "\r\n").repeat(300);
    let pos = row["at"].as_u64().unwrap() as usize;
    let at = (pos / line.encode_utf16().count()) * (line.len() + 1) + line.find("n;").unwrap();
    assert_eq!(&raw[at..at + 2], "n;");
    let state = EditorState::with_extensions(&raw, java_language().viewport_extension()).unwrap();
    let mut view = EditorView::<()>::new(state);
    let publish = |v: &mut EditorView<()>| {
        let len = v.state().text().len();
        v.force_lr_parsing(NativeLanguage::Java, len, usize::MAX)
            .unwrap();
        v.lr_syntax_tree(NativeLanguage::Java, len).unwrap()
    };
    let before = publish(&mut view);
    let change = ChangeSet::single(Change::new(at..at + 1, "longer")).unwrap();
    view.update(Transaction::new(change), (), |_| (None, ()))
        .unwrap();
    let after = publish(&mut view);
    assert_eq!(after.tree.root().range().end, raw.len() + 5);
    let old = before.fragment_tree_utf16.as_ref().unwrap();
    let old_objects = old.wast_objects().collect::<Vec<_>>();
    for (stage, tree) in [
        ("before", old),
        ("after", after.fragment_tree_utf16.as_ref().unwrap()),
    ] {
        let mut hash = 2166136261u32;
        let mut shared = vec![];
        for (i, o) in tree.wast_objects().enumerate() {
            if stage == "after"
                && let Some(j) = old_objects.iter().position(|p| o.same_object(p))
            {
                shared.push([i, j]);
            }
            for w in [
                o.term().map_or(u32::MAX, u32::from),
                o.range().start as u32,
                o.range().len() as u32,
            ] {
                hash = (hash ^ w).wrapping_mul(16777619);
            }
            for w in o.words().iter().flatten() {
                hash = (hash ^ u32::from(*w)).wrapping_mul(16777619);
            }
        }
        assert_eq!(json!({"hash":hash,"shared":shared}), row[stage], "{stage}");
    }
}
