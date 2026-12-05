use std::{ops::Range, sync::Arc};

use codemirror_lint::lint::{
    Severity,
    utf16::{LintDocument, PointDiagnostic, diagnostic, extension},
};
use codemirror_state::{
    EditError, Transaction as ByteTransaction,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionPlan, TransactionSpec,
    },
};

fn text(s: &str) -> Text {
    Text::from_lines(&[&s.encode_utf16().collect::<Vec<_>>()]).unwrap()
}

fn editor(extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(&text("abcd")),
        EditorSelection::single(0, 0),
        extensions,
    )
    .unwrap()
}

fn point(position: isize) -> PointDiagnostic {
    PointDiagnostic {
        position,
        severity: Severity::Warning,
        message: vec![0xd800, 0x0d, 0xde00],
    }
}

fn capture(state: &EditorState) -> LintDocument {
    LintDocument::capture(state).unwrap().unwrap()
}

fn changes(state: &EditorState, range: Range<usize>, insert: &str) -> ChangeSet {
    ChangeSet::of(state.text().len(), [Change::new(range, text(insert))]).unwrap()
}

fn put(state: &EditorState, pos: isize) -> EditorState {
    capture(state)
        .publication_plan(state, Some(point(pos)))
        .unwrap()
        .unwrap()
        .apply(state)
        .unwrap()
        .state
}

#[test]
fn accepts_eof_and_selection_only_updates_but_rejects_unsafe_geometry() {
    let start = editor(extension());
    let scan = capture(&start);
    assert_eq!(scan.text(), start.text());
    let empty = ChangeSet::of(start.text().len(), []).unwrap();
    let selected = start
        .update(&empty, Some(EditorSelection::single(1, 1)))
        .unwrap()
        .state;
    let eof = start.text().len() as isize;
    let mut plan = scan
        .publication_plan(&selected, Some(point(eof)))
        .unwrap()
        .unwrap();
    plan.selection = Some(EditorSelection::single(2, 2));
    let publish = plan.apply(&selected).unwrap();
    assert!(!publish.doc_changed());
    assert_eq!(
        publish.annotation(ByteTransaction::add_to_history_annotation()),
        Some(&false)
    );
    let state = publish.state;
    assert_eq!(state.selection(), &EditorSelection::single(2, 2));
    assert_eq!(state.text(), start.text());
    let located = diagnostic(&state).unwrap().unwrap();
    assert_eq!(located.position, eof as usize);
    assert_eq!(*located.diagnostic, point(eof));
    for invalid in [-1, isize::MIN, eof + 1, isize::MAX] {
        assert!(matches!(
            scan.publication_plan(&state, Some(point(invalid))),
            Err(EditError::InvalidRange)
        ));
        assert_eq!(diagnostic(&state).unwrap(), Some(located.clone()));
    }
    let appended = state
        .update(&changes(&state, 4..4, "!"), None)
        .unwrap()
        .state;
    let mapped = diagnostic(&appended).unwrap().unwrap();
    assert_eq!(mapped.position, 4);
    assert!(Arc::ptr_eq(&located.diagnostic, &mapped.diagnostic));
    assert_eq!(diagnostic(&start).unwrap(), None);
    // A publication (unlike the append) does not invalidate the capture.
    let replacement = scan
        .publication_plan(&state, Some(point(0)))
        .unwrap()
        .unwrap();
    let replaced = replacement.apply(&state).unwrap().state;
    assert_eq!(diagnostic(&replaced).unwrap().unwrap().position, 0);
    let cleared = scan
        .publication_plan(&replaced, None)
        .unwrap()
        .unwrap()
        .apply(&replaced)
        .unwrap();
    assert!(!cleared.doc_changed());
    assert_eq!(
        cleared.annotation(ByteTransaction::add_to_history_annotation()),
        Some(&false)
    );
    assert_eq!(diagnostic(&cleared.state).unwrap(), None);
}

#[test]
fn stale_replacement_and_clear_cannot_commit_after_equal_text_edits_or_restore() {
    let start = put(&editor(extension()), 2);
    let scan = capture(&start);
    let alphabet = changes(&start, 0..1, "x");
    let altered = start.update(&alphabet, None).unwrap();
    for current in [
        start
            .update(&changes(&start, 0..1, "a"), None)
            .unwrap()
            .state,
        altered.state.update(&altered.inverse, None).unwrap().state,
        start
            .update(&ChangeSet::from_json("[2,2]").unwrap(), None)
            .unwrap()
            .state,
        put(&editor(extension()), 2),
    ] {
        assert_eq!(current.text(), scan.text());
        let old = diagnostic(&current).unwrap().unwrap();
        for result in [Some(point(0)), None] {
            assert!(
                scan.publication_plan(&current, result.clone())
                    .unwrap()
                    .is_none()
            );
            let pending = scan.publication_plan(&start, result).unwrap().unwrap();
            let unchanged = pending.apply(&current).unwrap().state;
            assert_eq!(unchanged, current);
            assert_eq!(diagnostic(&unchanged).unwrap(), Some(old.clone()));
        }
    }
    // A proposed edit that was rejected does not advance the revision.
    let rejected = TransactionPlan::new(alphabet)
        .reject_changes()
        .unwrap()
        .apply(&start)
        .unwrap();
    assert!(!rejected.doc_changed());
    assert!(
        scan.publication_plan(&rejected.state, None)
            .unwrap()
            .is_some()
    );
}

#[test]
fn edits_drop_rebased_effects_and_ignore_effects_already_in_the_edit() {
    let start = put(&editor(extension()), 2);
    let scan = capture(&start);
    let edit = changes(&start, 0..1, "");
    let spec = TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&edit)),
        ..TransactionSpec::default()
    };
    let source = diagnostic(&start).unwrap().unwrap().diagnostic;
    for result in [Some(point(0)), None] {
        let mut pending = scan.publication_plan(&start, result).unwrap().unwrap();
        let merged = start
            .resolve_transaction(&[pending.as_spec(), spec])
            .unwrap();
        assert!(merged.effects.is_empty());
        // A low-level caller can bypass effect mapping, but not the commit guard.
        pending.changes = edit.clone();
        for plan in [merged, pending] {
            let edited = plan.apply(&start).unwrap();
            assert!(edited.doc_changed());
            let mapped = diagnostic(&edited.state).unwrap().unwrap();
            assert_eq!(mapped.position, 1);
            assert!(Arc::ptr_eq(&mapped.diagnostic, &source));
        }
    }
    assert_eq!(diagnostic(&start).unwrap().unwrap().position, 2);
}

#[test]
fn stale_plans_cannot_enter_a_reinstalled_field() {
    let slot = Compartment::new();
    let start = put(&editor(slot.of(extension())), 2);
    let scan = capture(&start);
    let reconfigure = |state: &EditorState, ext| {
        state
            .resolve_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(ext)],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply(state)
            .unwrap()
            .state
    };
    let detached = reconfigure(&start, Extension::group([]));
    assert!(LintDocument::capture(&detached).unwrap().is_none());
    assert_eq!(diagnostic(&detached).unwrap(), None);
    assert!(scan.publication_plan(&detached, None).unwrap().is_none());
    let attached = reconfigure(&detached, extension());
    assert_eq!(diagnostic(&attached).unwrap(), None);
    assert!(
        scan.publication_plan(&attached, Some(point(0)))
            .unwrap()
            .is_none()
    );
    let fresh = put(&attached, 3);
    for result in [Some(point(0)), None] {
        let mut plan = scan.publication_plan(&start, result).unwrap().unwrap();
        assert_eq!(plan.clone().apply(&fresh).unwrap().state, fresh);
        plan.effects.push(slot.reconfigure(extension()));
        let reinstalled = plan.apply(&detached).unwrap().state;
        assert!(LintDocument::capture(&reinstalled).unwrap().is_some());
        assert_eq!(diagnostic(&reinstalled).unwrap(), None);
    }
    assert_eq!(diagnostic(&start).unwrap().unwrap().position, 2);
}
