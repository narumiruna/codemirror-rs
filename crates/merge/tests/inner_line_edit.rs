//! Replay chunk subchanges from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{
    Chunk, DiffConfig, MergeView, MergeViewConfig, Side, UnifiedMergeConfig,
    original_doc_change_effect, unified_merge_state, unified_merge_view,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn inner_line_edits_keep_the_pinned_lf_position() {
    check_ending("LF");
}

#[test]
fn inner_line_edits_keep_the_pinned_crlf_position() {
    check_ending("CRLF");
}

fn check_ending(ending: &str) {
    let mut checked = 0;
    for line in include_str!("fixtures/merge_inner_line_edit.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        if name.split_whitespace().next() != Some(ending) {
            continue;
        }
        checked += 1;
        let [old_a, old_b] = texts(&row["initial"]);
        let [a, b] = texts(&row["raw"]);
        let i = index(&row["side"]);
        let side = [Side::A, Side::B][i];
        let at = index(&row["at"]);
        let edit = ChangeSet::single(Change::new(at..at, row["insert"].as_str().unwrap())).unwrap();
        let desc = edit.desc([old_a.len(), old_b.len()][i]).unwrap();
        let old = Chunk::build(&old_a, &old_b);
        let check = |chunks: &[Chunk], path: &str| {
            assert_eq!(geometry(chunks), row["chunks"], "{name}: {path}");
        };
        let fresh = Chunk::build(&a, &b);
        check(&fresh, "build");
        assert_eq!(
            fresh[0].apply(&a, &b, Side::A).unwrap(),
            b,
            "{name}: apply A"
        );
        assert_eq!(
            fresh[0].apply(&a, &b, Side::B).unwrap(),
            a,
            "{name}: apply B"
        );
        check(
            &Chunk::update(&old, &a, &b, side, &desc, DiffConfig::default()),
            "update",
        );

        let mut view = MergeView::new(
            EditorState::new(old_a.as_str()),
            EditorState::new(old_b.as_str()),
            MergeViewConfig::default(),
        )
        .unwrap();
        view.dispatch(side, Transaction::new(edit.clone())).unwrap();
        check(view.chunks(), "side-by-side edit");
        assert_eq!(
            view.state(Side::A).text(),
            &a,
            "{name}: side-by-side A bytes"
        );
        assert_eq!(
            view.state(Side::B).text(),
            &b,
            "{name}: side-by-side B bytes"
        );

        let mut state = EditorState::with_extensions(
            old_b.as_str(),
            unified_merge_view(UnifiedMergeConfig::new(old_a)),
        )
        .unwrap();
        let tx = if side == Side::A {
            Transaction::default().with_effects([original_doc_change_effect(&state, edit).unwrap()])
        } else {
            Transaction::new(edit)
        };
        state.update(tx).unwrap();
        let merge = unified_merge_state(&state).unwrap().unwrap();
        check(merge.chunks(), "unified edit");
        assert_eq!(merge.original(), &a, "{name}: unified A bytes");
        assert_eq!(state.text(), &b, "{name}: unified B bytes");
    }
    assert_eq!(checked, 4, "{ending}: text and blank edits on both sides");
}

fn texts(raw: &Value) -> [Text; 2] {
    [0, 1].map(|i| Text::new(raw[i].as_str().unwrap()))
}

fn index(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn geometry(chunks: &[Chunk]) -> Value {
    json!(chunks.iter().map(|chunk| {
        let (a, b) = (chunk.range(Side::A), chunk.range(Side::B));
        json!({
            "ranges": [a.start, a.end, b.start, b.end],
            "precise": chunk.precise(),
            "changes": chunk.absolute_changes().map(|c| [c.a.start, c.a.end, c.b.start, c.b.end]).collect::<Vec<_>>(),
        })
    }).collect::<Vec<_>>())
}
