//! Replay the SHA-512-verified @codemirror/merge 6.13.0 chunk geometry and actions.

use codemirror_merge::{
    Chunk, DiffConfig, MergeView, MergeViewConfig, Side, UnifiedMergeConfig, accept_chunk,
    original_doc_change_effect, reject_chunk, unified_merge_state, unified_merge_view,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_chunk_shared_break.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn shared_break_does_not_pull_in_the_previous_line() {
    for row in fixtures().filter(|row| row["step"].is_null()) {
        replay(&row);
    }
}

#[test]
fn shared_break_keeps_separate_chunks_when_either_document_changes() {
    for row in fixtures().filter(|row| !row["step"].is_null()) {
        replay(&row);
    }
}

#[test]
fn unequal_line_endings_are_not_discarded() {
    let a = Text::new("α\r\nold\r\n😀\r\n");
    let b = Text::new("α\nnew\r\n😀\r\n");
    let chunks = Chunk::build(&a, &b);
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].range(Side::A).start, 0);
    assert_eq!(chunks[0].range(Side::B).start, 0);
    assert_eq!(chunks[0].apply(&a, &b, Side::A).unwrap(), b);
    assert_eq!(chunks[0].apply(&a, &b, Side::B).unwrap(), a);
}

fn replay(row: &Value) {
    let name = string(&row["name"]);
    let [mut a, mut b] = [0, 1].map(|i| Text::new(string(&row["initial"][i])));
    let mut view_a = view(&a, &b, Side::A);
    let mut view_b = view(&a, &b, Side::B);
    let mut unified = EditorState::with_extensions(
        b.as_str(),
        unified_merge_view(UnifiedMergeConfig::new(a.clone())),
    )
    .unwrap();
    let step = &row["step"];
    if !step.is_null() {
        let initial = Chunk::build(&a, &b);
        let (side, doc) = if step["side"] == "A" {
            (Side::A, &mut a)
        } else {
            (Side::B, &mut b)
        };
        let [from, to] = [0, 1].map(|i| byte(&step["range"][i]));
        let changes = ChangeSet::single(Change::new(from..to, string(&step["insert"]))).unwrap();
        let desc = changes.desc(doc.len()).unwrap();
        changes.apply_to(doc).unwrap();
        let updated = Chunk::update(&initial, &a, &b, side, &desc, DiffConfig::default());
        assert_geometry(row, &a, &b, &updated);
        let edit = Transaction::new(changes.clone());
        view_a.dispatch(side, edit.clone()).unwrap();
        view_b.dispatch(side, edit.clone()).unwrap();
        unified
            .update(if side == Side::A {
                Transaction::default()
                    .with_effects([original_doc_change_effect(&unified, changes).unwrap()])
            } else {
                edit
            })
            .unwrap();
    }
    let merge = unified_merge_state(&unified).unwrap().unwrap();
    let chunks = Chunk::build(&a, &b);
    for actual in [
        chunks.as_slice(),
        merge.chunks(),
        view_a.chunks(),
        view_b.chunks(),
    ] {
        assert_geometry(row, &a, &b, actual);
    }
    let raw = json!([a.as_str(), b.as_str()]);
    assert_eq!(unified_docs(&unified), raw, "{name}");
    assert_eq!(view_docs(&view_a), raw, "{name}");
    assert_eq!(view_docs(&view_b), raw, "{name}");
    for at in row["before"].as_array().unwrap() {
        assert!(
            accept_chunk(&unified, Some(byte(at))).unwrap().is_none(),
            "{name}"
        );
        assert!(
            reject_chunk(&unified, Some(byte(at))).unwrap().is_none(),
            "{name}"
        );
    }
    for (i, chunk) in chunks.iter().enumerate() {
        let at = Some(chunk.range(Side::B).start);
        for (side, view, tx, action) in [
            (Side::A, &view_a, accept_chunk(&unified, at), 0),
            (Side::B, &view_b, reject_chunk(&unified, at), 1),
        ] {
            let expected = &row["actions"][i][action];
            let copied = chunk.apply(&a, &b, side).unwrap();
            assert_eq!(
                copied.as_str(),
                string(&expected[action]),
                "{name}: copy {side:?} {i}"
            );
            let mut state = unified.clone();
            state.update(tx.unwrap().unwrap()).unwrap();
            assert_eq!(
                &unified_docs(&state),
                expected,
                "{name}: unified {side:?} {i}"
            );
            let mut view = view.clone();
            assert!(view.revert(i).unwrap());
            assert_eq!(&view_docs(&view), expected, "{name}: revert {side:?} {i}");
        }
    }
    for (mut view, target) in [(view_a, &b), (view_b, &a)] {
        let mut state = unified.clone();
        for _ in &chunks {
            let merge = unified_merge_state(&state).unwrap().unwrap();
            let at = Some(merge.chunks()[0].range(Side::B).start);
            let tr = match view.config().revert_to.unwrap() {
                Side::A => accept_chunk(&state, at),
                Side::B => reject_chunk(&state, at),
            };
            state.update(tr.unwrap().unwrap()).unwrap();
            assert!(view.revert(0).unwrap(), "{name}");
        }
        assert!(
            unified_merge_state(&state)
                .unwrap()
                .unwrap()
                .chunks()
                .is_empty(),
            "{name}"
        );
        assert_eq!(
            unified_docs(&state),
            json!([target.as_str(), target.as_str()]),
            "{name}"
        );
        assert!(view.chunks().is_empty(), "{name}");
        for side in [Side::A, Side::B] {
            assert_eq!(view.state(side).text(), target, "{name}");
        }
    }
}

fn assert_geometry(row: &Value, a: &Text, b: &Text, chunks: &[Chunk]) {
    let name = string(&row["name"]);
    assert_eq!(
        chunks.len(),
        row["snapshot"].as_array().unwrap().len(),
        "{name}"
    );
    for (chunk, expected) in chunks.iter().zip(row["snapshot"].as_array().unwrap()) {
        let (ra, rb) = (chunk.range(Side::A), chunk.range(Side::B));
        assert_eq!(
            json!([ra.start, ra.end, rb.start, rb.end]),
            expected["ranges"],
            "{name}"
        );
        assert_eq!(chunk.precise(), expected["precise"], "{name}");
        let changes: Vec<_> = chunk.absolute_changes().collect();
        assert_eq!(
            changes.len(),
            expected["changes"].as_array().unwrap().len(),
            "{name}"
        );
        for (actual, ch) in changes.iter().zip(expected["changes"].as_array().unwrap()) {
            let [mut sa, ea, mut sb, eb] = [0, 1, 2, 3].map(|i| byte(&ch[i]));
            if sa < ra.start || sb < rb.start {
                // The pin's negative relative offsets include a shared line
                // ending outside the chunk. Native changes stay inside it.
                let ending = &a.as_str()[sa..ra.start];
                assert!(matches!(ending, "\n" | "\r\n") && ending == &b.as_str()[sb..rb.start]);
                (sa, sb) = (ra.start, rb.start);
            }
            assert_eq!(actual.a, sa..ea, "{name}");
            assert_eq!(actual.b, sb..eb, "{name}");
        }
    }
}

fn view(a: &Text, b: &Text, destination: Side) -> MergeView {
    MergeView::new(
        EditorState::new(a.as_str()),
        EditorState::new(b.as_str()),
        MergeViewConfig {
            revert_to: Some(destination),
            ..MergeViewConfig::default()
        },
    )
    .unwrap()
}

fn view_docs(view: &MergeView) -> Value {
    json!([
        view.state(Side::A).text().as_str(),
        view.state(Side::B).text().as_str()
    ])
}

fn unified_docs(state: &EditorState) -> Value {
    let merge = unified_merge_state(state).unwrap().unwrap();
    json!([merge.original().as_str(), state.text().as_str()])
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap()
}
