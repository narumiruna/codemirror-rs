use std::sync::Arc;

use codemirror_collab::{
    Collab, CollabConfig, CollabError, Update, collab, collab_state, receive_updates,
};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};

#[test]
fn installed_session_exposes_the_confirmed_wire_base() {
    replay(true);
}

#[test]
fn standalone_session_exposes_the_confirmed_wire_base() {
    replay(false);
}

fn replay(installed: bool) {
    let (mut state, mut standalone) = if installed {
        (
            EditorState::with_extensions("é🦊a", collab(CollabConfig::new("a", 7))).unwrap(),
            None,
        )
    } else {
        let state = EditorState::new("é🦊a");
        let standalone = Collab::new("a", 7, &state);
        (state, Some(standalone))
    };
    let mut expected = include_str!("fixtures/collab_synced_text.tsv").lines();
    let mut record = |label, state: &EditorState, session: &Collab| {
        let confirmed = session.synced_text();
        let mut optimistic = confirmed.clone();
        let wire: Vec<_> = session
            .sendable_updates()
            .iter()
            .map(|update| {
                let wire = update.changes().to_utf16_json(&optimistic).unwrap();
                ChangeSet::from_utf16_json(&wire, &optimistic)
                    .unwrap()
                    .apply_to(&mut optimistic)
                    .unwrap();
                wire.to_string()
            })
            .collect();
        assert_eq!(state.text(), &optimistic);
        let row = format!(
            "{label}\t{}\t{}\t{}\t{}\t[{}]",
            session.synced_version(),
            confirmed.as_str(),
            confirmed.len(),
            optimistic.as_str(),
            wire.join(","),
        );
        assert_eq!(row, expected.next().unwrap());
    };
    let snapshot = |state: &EditorState, standalone: &Option<Collab>| match standalone {
        Some(session) => Arc::new(session.clone()),
        None => collab_state(state).unwrap().unwrap(),
    };
    let receive = |state: &mut EditorState, standalone: &mut Option<Collab>, update: Update| {
        let version = snapshot(state, standalone).synced_version();
        match standalone {
            Some(session) => session.receive_updates(state, version, &[update]),
            None => Ok(state.update(receive_updates(state, version, &[update])?)?),
        }
    };
    let change = |range, text| ChangeSet::single(Change::new(range, text)).unwrap();
    let initial = snapshot(&state, &standalone);
    record("initial", &state, &initial);
    for (label, changes) in [
        ("first edit", change(6..7, "!")),
        ("second edit", change(6..6, "λ")),
    ] {
        let transaction = Transaction::new(changes);
        match &mut standalone {
            Some(session) => session.apply_local(&mut state, transaction).unwrap(),
            None => state.update(transaction).unwrap(),
        }
        record(label, &state, &snapshot(&state, &standalone));
    }

    let peer = Update::new("b", change(0..2, "ab"), initial.synced_text().len()).unwrap();
    receive(&mut state, &mut standalone, peer).unwrap();
    let rebased = snapshot(&state, &standalone);
    record("peer receipt", &state, &rebased);
    let head = &rebased.sendable_updates()[0];
    let origin = head.origin_context().unwrap().start_text();
    // Both texts have the same byte length and byte boundaries at the edit,
    // but using the origin would submit the wrong UTF-16 offset.
    assert_eq!(origin.len(), rebased.synced_text().len());
    assert_eq!(
        head.changes().to_utf16_json(origin).unwrap().to_string(),
        r#"[3,[1,"!"]]"#
    );

    let bad_echo = Update::new("a", change(6..7, "?"), rebased.synced_text().len()).unwrap();
    assert_eq!(
        receive(&mut state, &mut standalone, bad_echo),
        Err(CollabError::MismatchedAcknowledgement)
    );
    let after_rejection = snapshot(&state, &standalone);
    assert_eq!(after_rejection.synced_text(), rebased.synced_text());
    assert_eq!(after_rejection.synced_version(), rebased.synced_version());
    assert_eq!(
        after_rejection.sendable_updates(),
        rebased.sendable_updates()
    );

    for label in ["partial echo", "full echo"] {
        let current = snapshot(&state, &standalone);
        let confirmed = current.synced_text();
        let head = &current.sendable_updates()[0];
        let wire = head.changes().to_utf16_json(confirmed).unwrap();
        let changes = ChangeSet::from_utf16_json(&wire, confirmed).unwrap();
        let echo = Update::new(head.client_id(), changes, confirmed.len()).unwrap();
        receive(&mut state, &mut standalone, echo).unwrap();
        record(label, &state, &snapshot(&state, &standalone));
    }
    assert!(expected.next().is_none());
    drop(state);
    drop(standalone);
    assert_eq!(initial.synced_text().as_str(), "é🦊a");
    assert_eq!(rebased.synced_text().as_str(), "ab🦊a");
    assert_eq!(rebased.sendable_updates().len(), 2);
}
