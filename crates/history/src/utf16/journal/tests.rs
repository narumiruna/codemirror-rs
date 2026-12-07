use super::*;

fn changes(json: &str) -> ChangeSet {
    ChangeSet::from_json(json).unwrap()
}

fn caret(at: usize) -> EditorSelection {
    (&codemirror_state::utf16::EditorSelection::single(at, at)).into()
}

impl PartialEq for EditorSelection {
    fn eq(&self, other: &Self) -> bool {
        self.equals(other, true)
    }
}

fn accepted<'a>(change: &'a ChangeSet, selection: &'a EditorSelection) -> AcceptedEdit<'a> {
    AcceptedEdit {
        changes: change,
        inverse: change,
        start_selection: selection,
        inverse_effects: Vec::new(),
    }
}

#[test]
fn selection_and_mapping_share_older_edits_without_copying_their_payloads() {
    let original = Journal::from_branches(
        Branch {
            entries: VecDeque::from([
                Entry::new(Edit::default(), vec![caret(0)]),
                Entry::new(
                    Edit::new(changes(r#"[[1,"a"],1]"#), caret(0), Vec::new()),
                    vec![caret(0)],
                ),
                Entry::new(
                    Edit::new(changes(r#"[1,[1,"\udc00"]]"#), caret(1), Vec::new()),
                    vec![caret(0)],
                ),
            ]),
        },
        Branch {
            entries: VecDeque::from([Entry::new(
                Edit::new(changes(r#"[[1,"r"],1]"#), caret(0), Vec::new()),
                Vec::new(),
            )]),
        },
    );
    let wire = original.to_json();
    let mut draft = original.clone();
    assert!(Arc::ptr_eq(&original.undo, &draft.undo));
    assert!(Arc::ptr_eq(&original.redo, &draft.redo));

    draft
        .record(
            accepted(&changes("[2]"), &caret(1)),
            RecordOptions {
                explicit_selection: true,
                metadata: UpdateMetadata::default(),
                min_depth: 100,
                new_group_delay: 500,
            },
            |_| panic!("selection update must not call the edit join predicate"),
        )
        .unwrap();

    assert!(!Arc::ptr_eq(&original.undo, &draft.undo));
    assert!(Arc::ptr_eq(&original.redo, &draft.redo));
    assert!(Arc::ptr_eq(
        &original.undo.entries[2].edit,
        &draft.undo.entries[2].edit
    ));
    assert_eq!(original.undo.selections_after(), &[caret(0)]);
    assert_eq!(draft.undo.selections_after(), &[caret(0), caret(1)]);

    draft
        .map(&changes(r#"[2,[0,"\ud800"]]"#), UpdateMetadata::default())
        .unwrap();
    let old = &original.undo.entries[1];
    let shared = &draft.undo.entries[1];
    assert!(Arc::ptr_eq(&old.edit, &shared.edit));
    assert!(Arc::ptr_eq(
        old.selections_after.as_ref().unwrap(),
        shared.selections_after.as_ref().unwrap()
    ));
    assert!(Arc::ptr_eq(
        original.undo.entries[0].selections_after.as_ref().unwrap(),
        draft.undo.entries[0].selections_after.as_ref().unwrap()
    ));
    assert!(!Arc::ptr_eq(
        &original.undo.entries[2].edit,
        &draft.undo.entries[2].edit
    ));
    assert!(draft.undo.entries[2].edit.older_mapping.is_some());
    assert!(draft.redo.entries[0].edit.older_mapping.is_some());
    assert_eq!(original.to_json(), wire);
    let mapped = draft.to_json();
    assert_eq!(Journal::from_json(3, &mapped).unwrap().to_json(), mapped);
}

#[test]
fn replay_does_not_pop_until_commit_and_stores_accepted_replacement() {
    let original = Journal::from_branches(
        Branch {
            entries: VecDeque::from([Entry::new(Edit::default(), vec![caret(0)])]),
        },
        Branch::default(),
    );
    let mut draft = original.clone();
    {
        let replay = draft
            .prepare_replay(false, true, &caret(1))
            .unwrap()
            .unwrap();
        assert!(matches!(replay.request(), ReplayRequest::Selection(s) if *s == caret(0)));
    }
    assert!(Arc::ptr_eq(&original.undo, &draft.undo));
    assert!(Arc::ptr_eq(&original.redo, &draft.redo));

    let replacement = changes(r#"[[1,"a"]]"#);
    draft
        .prepare_replay(false, true, &caret(1))
        .unwrap()
        .unwrap()
        .commit(accepted(&replacement, &caret(1)), 100);
    assert_eq!(draft.undo.selections_after().len(), 0);
    assert_eq!(original.undo.selections_after(), &[caret(0)]);
    assert!(original.redo.entries.is_empty());
    assert_eq!(draft.redo.entries[0].edit.changes, Some(replacement));
    assert_eq!(draft.redo.entries[0].edit.selection, Some(caret(0)));
}

#[test]
fn a_failing_join_leaves_branches_and_grouping_unchanged() {
    let mut journal = Journal::default();
    let change = changes(r#"[[1,"a"]]"#);
    let selection = caret(0);
    let options = |time, user_event| RecordOptions {
        explicit_selection: false,
        metadata: UpdateMetadata {
            time: Some(time),
            user_event: Some(user_event),
            ..UpdateMetadata::default()
        },
        min_depth: 100,
        new_group_delay: 20,
    };

    journal
        .record(
            accepted(&change, &selection),
            options(100, "input.type"),
            |_| panic!("no preceding edit"),
        )
        .unwrap();
    let original = journal.clone();
    let result = journal.record(
        accepted(&change, &selection),
        options(110, "input.type.compose"),
        |adjacent| {
            assert!(adjacent);
            Err(EditError::InvalidRange)
        },
    );
    assert_eq!(result, Err(EditError::InvalidRange));
    assert!(Arc::ptr_eq(&original.undo, &journal.undo));
    assert!(Arc::ptr_eq(&original.redo, &journal.redo));

    journal
        .record(
            accepted(&change, &selection),
            options(125, "input.type"),
            |_| panic!("a failed update must not advance the clock"),
        )
        .unwrap();
    assert_eq!(journal.undo.entries.len(), 2);
}
