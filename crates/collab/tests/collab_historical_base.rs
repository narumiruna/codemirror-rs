use codemirror_collab::{
    Collab, CollabConfig, Update, collab, collab_state, rebase_updates, receive_updates,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};

#[test]
fn installed_origins_keep_their_authority_base_after_a_stale_submission() {
    replay(true);
}

#[test]
fn standalone_origins_keep_their_authority_base_after_a_stale_submission() {
    replay(false);
}

fn replay(installed: bool) {
    let mut state = if installed {
        EditorState::with_extensions("é🦊x", collab(CollabConfig::new("a", 7))).unwrap()
    } else {
        EditorState::new("é🦊x")
    };
    let mut standalone = (!installed).then(|| Collab::new("a", 7, &state));
    let mut authority = state.text().clone();
    let mut history = Vec::new();
    let mut expected = include_str!("fixtures/collab_historical_base.tsv").lines();
    let mut record = |name, version, base: &Text, doc: &Text, queue: &[Update]| {
        let mut text = base.clone();
        let wire = queue
            .iter()
            .map(|update| {
                let json = update.changes().to_utf16_json(&text).unwrap();
                update.apply_to(&mut text).unwrap();
                json.to_string()
            })
            .collect::<Vec<_>>();
        assert_eq!(&text, doc, "{name}: confirmed text plus queued changes");
        assert_eq!(
            format!(
                "{name}\t{version}\t{}\t{}\t[{}]",
                base.as_str(),
                doc.as_str(),
                wire.join(",")
            ),
            expected.next().unwrap(),
        );
    };
    let snapshot = |state: &EditorState, standalone: &Option<Collab>| {
        standalone
            .clone()
            .unwrap_or_else(|| (*collab_state(state).unwrap().unwrap()).clone())
    };
    let local = |state: &mut EditorState, standalone: &mut Option<Collab>, changes| {
        let tr = Transaction::new(changes);
        if let Some(session) = standalone {
            session.apply_local(state, tr).unwrap();
        } else {
            state.update(tr).unwrap();
        }
    };
    let receive =
        |state: &mut EditorState, standalone: &mut Option<Collab>, version, updates: &[Update]| {
            if let Some(session) = standalone {
                session.receive_updates(state, version, updates).unwrap();
            } else {
                state
                    .update(receive_updates(state, version, updates).unwrap())
                    .unwrap();
            }
        };
    let wire_copy = |update: &Update, base: &Text| {
        let wire = update.changes().to_utf16_json(base).unwrap();
        let changes = ChangeSet::from_utf16_json(&wire, base).unwrap();
        Update::new(update.client_id(), changes, base.len()).unwrap()
    };
    let edit = |range, insert| ChangeSet::single(Change::new(range, insert)).unwrap();

    local(&mut state, &mut standalone, edit(6..7, "λ"));
    let sent = snapshot(&state, &standalone);
    let first = sent.sendable_updates()[0].clone();
    let submitted = [wire_copy(&first, sent.synced_text())];
    let mut record_live =
        |name, state: &EditorState, standalone: &Option<Collab>, authority: &Text| {
            let session = snapshot(state, standalone);
            let base = session.synced_text();
            assert_eq!(base, authority, "{name}");
            record(
                name,
                session.synced_version(),
                base,
                state.text(),
                session.sendable_updates(),
            );
        };
    record_live("submitted", &state, &standalone, &authority);

    let peer = Update::new("b", edit(0..2, "ab"), authority.len()).unwrap();
    peer.apply_to(&mut authority).unwrap();
    assert_eq!(authority.len(), sent.synced_text().len());
    assert_ne!(
        first.changes().to_utf16_json(&authority).unwrap(),
        first.changes().to_utf16_json(sent.synced_text()).unwrap(),
        "equal byte lengths do not make the authority revisions interchangeable"
    );
    history.push(peer);
    receive(&mut state, &mut standalone, 7, &history);
    record_live("peer receipt", &state, &standalone, &authority);
    local(&mut state, &mut standalone, edit(8..8, "?"));
    let second = snapshot(&state, &standalone).sendable_updates()[1].clone();

    let first_echo = rebase_updates(&submitted, &history).unwrap();
    let [first_echo] = first_echo.as_slice() else {
        panic!("expected one rebased submission");
    };
    first_echo.apply_to(&mut authority).unwrap();
    history.push(first_echo.clone());
    receive(&mut state, &mut standalone, 8, &history[1..]);
    record_live("partial echo", &state, &standalone, &authority);
    assert!(rebase_updates(&submitted, &history).unwrap().is_empty());
    record_live("retry", &state, &standalone, &authority);

    let current = snapshot(&state, &standalone);
    let last = wire_copy(&current.sendable_updates()[0], current.synced_text());
    last.apply_to(&mut authority).unwrap();
    receive(&mut state, &mut standalone, 9, &[last]);
    record_live("final echo", &state, &standalone, &authority);
    drop(state);
    drop(standalone);
    drop(current);
    drop(sent);

    let first = first.origin_context().unwrap();
    let second = second.origin_context().unwrap();
    for (name, historical, doc) in [
        (
            "first origin result",
            first.collab_state().unwrap(),
            first.new_text(),
        ),
        (
            "second origin start",
            second.start_collab_state().unwrap(),
            second.start_text(),
        ),
        (
            "second origin result",
            second.collab_state().unwrap(),
            second.new_text(),
        ),
    ] {
        record(
            name,
            historical.synced_version().unwrap(),
            historical.synced_text().unwrap(),
            doc,
            &historical.sendable_updates().unwrap(),
        );
    }
    assert!(expected.next().is_none());
}
