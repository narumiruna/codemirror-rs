use codemirror_collab::utf16::{Authority, AuthorityError, Replica, ReplicaError, Update};
use codemirror_state::{
    EditError, SerializationError,
    utf16::{ChangeSet, Text},
};

#[test]
fn rejects_invalid_submissions_without_committing_a_prefix() {
    let start = 7;
    let mut authority = Authority::new(start, Text::from_json(r#"["😀"]"#).unwrap());
    authority
        .accept_updates_json(start, &[("b", r#"[[0,"!"],2]"#)])
        .unwrap();
    let before = authority.clone();
    let good = ("a", r#"[1,[1,"\udc00"]]"#);
    let cases: &[(_, &[_], _)] = &[
        (
            6,
            &[],
            AuthorityError::UnexpectedVersion {
                oldest: 7,
                current: 8,
                received: 6,
            },
        ),
        (
            9,
            &[],
            AuthorityError::UnexpectedVersion {
                oldest: 7,
                current: 8,
                received: 9,
            },
        ),
        (
            7,
            &[good, ("a", r#"[[2,"\u123"]]"#)],
            AuthorityError::Json(SerializationError::InvalidFormat("UTF-16 change set")),
        ),
        (
            7,
            &[("a", "[3]")],
            AuthorityError::Edit(EditError::MismatchedLength),
        ),
        (
            7,
            &[good, ("a", "[1]")],
            AuthorityError::Edit(EditError::MismatchedLength),
        ),
        (7, &[good, ("b", "[2]")], AuthorityError::MixedClientIds),
    ];
    for &(base, submissions, error) in cases {
        assert_eq!(authority.accept_updates_json(base, submissions), Err(error));
        assert_eq!(authority.version(), before.version());
        assert_eq!(authority.text(), before.text());
        assert_eq!(authority.updates_since(start), before.updates_since(start));
    }
    assert!(authority.updates_since(8).unwrap().is_empty());
    assert_eq!(authority.updates_since(9), Err(cases[1].2));
    assert_eq!(authority.accept_updates_json(7, &[]).unwrap(), (8, &[][..]));
}

#[test]
fn checks_own_acknowledgements_exactly_and_in_queue_order() {
    let mut authority = Authority::new(7, Text::from_json(r#"["AB😀"]"#).unwrap());
    let head = ("a", r#"[1,1,[2,"\udc00\n"]]"#);
    let tail = ("a", r#"[2,[2,"\ud801!"]]"#);
    let batch = [head, tail];
    let (_, accepted) = authority.accept_updates_json(7, &batch).unwrap();
    assert_eq!(accepted[0].changes().to_json(), head.1); // Split unchanged parts stay intact.
    assert_eq!(accepted[1].changes().to_json(), tail.1);
    let before = authority.clone();

    for submissions in [
        [tail, head],
        [("a", r#"[2,[2,"\udc00\n"]]"#), tail],
        [("a", r#"[1,1,[2,"\udc01\n"]]"#), tail],
        [("a", r#"[1,1,[2,"\udc00",""]]"#), tail],
        [head, ("a", r#"[2,[2,"\ud802!"]]"#)],
    ] {
        assert_eq!(
            authority.accept_updates_json(7, &submissions),
            Err(AuthorityError::MismatchedAcknowledgement),
        );
        assert_eq!(authority.version(), 9);
        assert_eq!(authority.text(), before.text());
        assert_eq!(authority.updates_since(7), before.updates_since(7));
    }
    // The shorter prefix is an already accepted retry. JSON spelling is not
    // part of the comparison, but a new submission at head is not a retry.
    assert_eq!(
        authority
            .accept_updates_json(7, &[("a", r#"[1, 1, [2,"\uDC00\u000a"]]"#)])
            .unwrap(),
        (9, &[][..]),
    );
    let (from, accepted) = authority.accept_updates_json(9, &[tail]).unwrap();
    assert_eq!(from, 9);
    assert_eq!(accepted.len(), 1);
    assert_eq!(authority.version(), 10);
}

#[test]
fn checks_version_overflow_only_for_newly_accepted_updates() {
    let start = usize::MAX - 1;
    let mut authority = Authority::new(start, Text::default());
    let first = ("a", r#"[[0,"\udc00"]]"#);
    let both = [first, ("a", r#"[1,[0,"", "\ud800"]]"#)];
    assert_eq!(
        authority.accept_updates_json(start, &both),
        Err(AuthorityError::VersionOverflow)
    );
    assert_eq!(authority.version(), start);
    assert!(authority.text().is_empty());
    assert!(authority.updates_since(start).unwrap().is_empty());

    authority.accept_updates_json(start, &[first]).unwrap();
    assert_eq!(
        authority.accept_updates_json(start, &both),
        Err(AuthorityError::VersionOverflow)
    );
    assert_eq!(
        authority.accept_updates_json(start, &[first]).unwrap(),
        (usize::MAX, &[][..])
    );
    assert_eq!(authority.version(), usize::MAX);
    assert_eq!(authority.updates_since(start).unwrap().len(), 1);
    assert_eq!(authority.text().to_json(), r#"["\udc00"]"#);
}

#[test]
fn rejects_rebases_with_unmatched_terminal_zero_width_gaps() {
    let text = Text::from_json(r#"["A"]"#).unwrap();
    let mut authority = Authority::new(0, text.clone());
    let mut client = Replica::new("a", 0, text);
    let changes = r#"[1,[0,"\ud800"]]"#;
    client
        .apply_local(ChangeSet::from_json(changes).unwrap())
        .unwrap();
    // Applying an exact-base update preserves the explicit unchanged span;
    // mapping over it fails in the pin when only one side has the zero span.
    let (from, accepted) = authority.accept_updates_json(0, &[("b", "[1,0]")]).unwrap();
    assert_eq!(accepted[0].changes().to_json(), "[1,0]");
    assert_eq!(
        client.receive_updates(from, accepted),
        Err(ReplicaError::Edit(EditError::MismatchedLength)),
    );
    assert_eq!(client.synced_version(), 0);
    assert_eq!(client.sendable_updates()[0].changes().to_json(), changes);
    assert_eq!(
        authority.accept_updates(0, client.sendable_updates()),
        Err(AuthorityError::Edit(EditError::MismatchedLength)),
    );
    assert_eq!(authority.version(), 1);
    assert_eq!(client.synced_text(), Some(authority.text()));
}

#[test]
fn rebases_matching_terminal_zero_width_gaps() {
    let mut authority = Authority::new(0, Text::from_json(r#"["A"]"#).unwrap());
    authority.accept_updates_json(0, &[("b", "[1,0]")]).unwrap();
    let (_, accepted) = authority
        .accept_updates_json(0, &[("a", r#"[1,[0,"!"],0]"#)])
        .unwrap();
    assert_eq!(accepted[0].changes().to_json(), r#"[1,[0,"!"]]"#);
}

#[test]
fn optional_effects_preserve_checked_update_behavior() {
    let changes = ChangeSet::from_json(r#"[1,[0,"!"]]"#).unwrap();
    let omitted = Update::new("a", changes.clone());
    let empty = omitted.clone().with_effects([]);
    assert!(omitted.effects_payload().is_none());
    assert!(empty.effects_payload().unwrap().is_empty());
    assert!(omitted.effects().is_empty());
    assert!(empty.effects().is_empty());
    assert_eq!(omitted, empty);

    let text = Text::from_json(r#"["A"]"#).unwrap();
    let mut replica = Replica::new("a", 7, text.clone());
    replica.apply_local(changes).unwrap();
    let local = &replica.sendable_updates()[0];
    assert!(local.effects_payload().unwrap().is_empty());

    let mut authority = Authority::new(7, text);
    let (_, peer) = authority
        .accept_updates_json(7, &[("b", r#"[[0,"P"],1]"#)])
        .unwrap();
    assert!(peer[0].effects_payload().is_none());
    let (_, accepted) = authority.accept_updates(7, &[omitted]).unwrap();
    assert!(accepted[0].effects_payload().is_none());
    replica
        .receive_updates(7, authority.updates_since(7).unwrap())
        .unwrap();
    assert!(replica.sendable_updates().is_empty());
    assert_eq!(replica.text(), authority.text());
}
