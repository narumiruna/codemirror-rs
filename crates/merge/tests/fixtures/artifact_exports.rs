//! Compiled by artifact.sh as an external consumer of the extracted .crate.
use codemirror_rs::{
    merge::stock::{
        Change, Chunk, Editor, MergeView, PaneConfig, accept_chunk, diff, get_chunks,
        get_original_doc, go_to_next_chunk, go_to_previous_chunk, merge_view_siblings,
        original_doc_change_effect, presentable_diff, reject_chunk, uncollapse_unchanged,
        unified_merge_view, update_original_doc,
    },
    utf16::{ChangeSet, EditorSelection, EditorState, Text, TextInput, TransactionSpec},
};

#[test]
fn stock_entry_from_the_distributed_crate() {
    let (a, b) = ([65], [66]);
    let expected = [Change::new(0, 1, 0, 1)];
    let opts = Default::default();
    assert_eq!(diff(&a, &b, &opts), expected);
    assert_eq!(presentable_diff(&a, &b, &opts), expected);
    let original = Text::from_units(&a).unwrap();
    assert_eq!(
        Chunk::build(&original, &Text::from_units(&b).unwrap(), &opts)
            .unwrap()
            .len(),
        1
    );
    let pane = |doc| PaneConfig {
        doc: TextInput::Units(doc),
        selection: EditorSelection::single(0, 0),
        extensions: Default::default(),
    };
    let p = MergeView::from_panes(pane(&a), pane(&b), Default::default()).unwrap();
    assert!(merge_view_siblings(&p.a).unwrap().b.same_view(&p.b));
    let state = EditorState::new_with_extensions(
        TextInput::Units(&b),
        EditorSelection::single(0, 0),
        unified_merge_view(original, Default::default()),
    )
    .unwrap();
    let view = Editor::new(state);
    assert_eq!(get_original_doc(&view.state()).unwrap().to_units(), a);
    assert_eq!(get_chunks(&view.state()).unwrap().unwrap().chunks.len(), 1);
    let effect = original_doc_change_effect(&view.state(), ChangeSet::of(1, []).unwrap()).unwrap();
    assert!(effect.get(update_original_doc()).is_some());
    view.dispatch(&[TransactionSpec {
        effects: &[effect, uncollapse_unchanged().of(0)],
        ..Default::default()
    }])
    .unwrap();
    assert!(!go_to_next_chunk(&view).unwrap());
    assert!(!go_to_previous_chunk(&view).unwrap());
    assert!(reject_chunk(&view, None).unwrap());
    assert!(!accept_chunk(&view, None).unwrap());
}
