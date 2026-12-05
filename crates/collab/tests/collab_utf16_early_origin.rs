use codemirror_collab::utf16::{CollabConfig, collab, get_synced_version, sendable_updates};
use codemirror_state::utf16::{
    ChangeSet, EditorSelection, EditorState, Extension, StateField, TextInput,
};

#[test]
fn reads_the_new_origin_during_a_different_field_update() {
    let observer = StateField::new(
        |_| Ok(String::new()),
        |_, update| {
            let queue = sendable_updates(*update.state()).unwrap();
            let origin = queue.last().unwrap().origin_context().unwrap();
            assert!(origin.start_state().is_none());
            assert!(origin.state().is_none());
            let (start, result) = origin.states_in(update).expect("active origin");
            Ok(format!(
                "{}\t{}\t{}\t{}\t{}\t{}",
                String::from_utf16(&start.text().to_units()).unwrap(),
                start.selection().main().head(),
                String::from_utf16(&result.text().to_units()).unwrap(),
                result.selection().main().head(),
                get_synced_version(result).unwrap(),
                queue.len(),
            ))
        },
    );
    let extension = collab(CollabConfig::new("local", 7));
    for row in include_str!("fixtures/collab_utf16_early_origin.tsv").lines() {
        let (name, expected) = row.split_once('\t').unwrap();
        let read = (&observer).into();
        let collab = extension.clone();
        let extensions = match name {
            "observer first" => [read, collab],
            "collab first" => [collab, read],
            _ => panic!("unknown oracle case: {name}"),
        };
        let start = EditorState::new_with_extensions(
            TextInput::Units(&[b'a'.into(), b'b'.into()]),
            EditorSelection::single(1, 1),
            Extension::group(extensions),
        )
        .unwrap();
        let changes = ChangeSet::from_json(r#"[1,[0,"X"],1]"#).unwrap();
        let result = start
            .update(&changes, Some(EditorSelection::single(2, 2)))
            .unwrap()
            .state;
        let queue = sendable_updates(result.context()).unwrap();
        let origin = queue.last().unwrap().origin_context().unwrap();
        assert_eq!(origin.start_state().unwrap().text(), start.text());
        assert_eq!(origin.state().unwrap().text(), result.text());
        assert_eq!(origin.revision().unwrap().synced_version(), 7);
        assert_eq!(
            result.field(&observer).unwrap().unwrap().as_str(),
            expected,
            "{name}"
        );
    }
}

#[test]
fn another_evaluation_cannot_borrow_an_unresolved_origin() {
    let observer = StateField::new(
        |_| Ok(()),
        |_, update| {
            let mut queue = sendable_updates(*update.state()).unwrap();
            let local = queue.pop().unwrap();
            let probe = StateField::new(
                |_| Ok(()),
                move |_, other| {
                    let origin = local.origin_context().unwrap();
                    assert!(origin.state().is_none());
                    assert!(other.is_candidate(&other.candidate_identity()));
                    assert!(origin.states_in(other).is_none());
                    Ok(())
                },
            );
            let other_start = EditorState::new_with_extensions(
                TextInput::Text(update.start().text()),
                update.start().selection().clone(),
                (&probe).into(),
            )
            .unwrap();
            update.transaction().clone().apply(&other_start).unwrap();
            Ok(())
        },
    );
    let start = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([(&observer).into(), collab(CollabConfig::new("local", 7))]),
    )
    .unwrap();
    start
        .update(&ChangeSet::from_json(r#"[[0,"X"]]"#).unwrap(), None)
        .unwrap();
}
