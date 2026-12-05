use std::collections::BTreeMap;

use codemirror_collab::utf16::{Authority, Replica, ReplicaError, Update};
use codemirror_state::{
    EditError, SerializationError,
    utf16::{Change, ChangeSet, Text},
};

const PINNED: &str = include_str!("fixtures/collab_utf16.tsv");

#[test]
fn replays_pinned_collaboration_on_different_surrogate_halves() {
    let mut rows = PINNED
        .lines()
        .take_while(|row| !row.starts_with("identity-rebase\t"));
    let first: Vec<_> = rows.next().unwrap().split('\t').collect();
    let ["start", version, text] = first.as_slice() else {
        panic!("expected a start row");
    };
    let start = version.parse::<usize>().unwrap();
    let mut authority = Authority::new(start, Text::from_json(text).unwrap());
    let mut submissions = BTreeMap::new();
    let mut clients = [
        Replica::new("a", start, authority.text().clone()),
        Replica::new("b", start, authority.text().clone()),
    ];
    let index = |id: &str| match id {
        "a" => 0,
        "b" => 1,
        _ => panic!("unknown client: {id}"),
    };

    for row in rows {
        let fields: Vec<_> = row.split('\t').collect();
        match fields.as_slice() {
            ["edit", id, json] => clients[index(id)]
                .apply_local(ChangeSet::from_json(json).unwrap())
                .unwrap(),
            ["save", name, id, version, count] => {
                let client = &clients[index(id)];
                let version = version.parse::<usize>().unwrap();
                let count = count.parse::<usize>().unwrap();
                assert_eq!(client.synced_version(), version, "{row}");
                let queue: Vec<_> = client.sendable_updates()[..count]
                    .iter()
                    .map(|update| {
                        assert_eq!(update.client_id(), Some(*id));
                        update.changes().to_json()
                    })
                    .collect();
                assert!(submissions.insert(*name, (version, *id, queue)).is_none());
            }
            ["accept", name, version, text, expected @ ..] => {
                let (base, id, queue) = &submissions[name];
                let wire: Vec<_> = queue.iter().map(|json| (*id, json.as_str())).collect();
                let (from, accepted) = authority.accept_updates_json(*base, &wire).unwrap();
                assert_eq!(from.to_string(), *version, "{row}");
                assert_eq!(accepted.len(), expected.len(), "{row}");
                for (update, json) in accepted.iter().zip(expected) {
                    assert_eq!(update.client_id(), Some(*id), "{row}");
                    assert_eq!(update.changes().to_json(), *json, "{row}");
                }
                assert_eq!(authority.version(), from + expected.len(), "{row}");
                assert_eq!(authority.text().to_json(), *text, "{row}");
            }
            ["receive", id, from, count] => {
                let from = from.parse::<usize>().unwrap();
                let count = count.parse::<usize>().unwrap();
                let accepted = &authority.updates_since(from).unwrap()[..count];
                clients[index(id)].receive_updates(from, accepted).unwrap();
            }
            ["replica", id, version, confirmed, visible, queue] => {
                let client = &clients[index(id)];
                assert_eq!(client.client_id(), Some(*id));
                assert_eq!(client.synced_version().to_string(), *version, "{row}");
                let authority_text = client.synced_text().unwrap();
                assert_eq!(authority_text.to_json(), *confirmed, "{row}");
                assert_eq!(client.text().to_json(), *visible, "{row}");
                let mut reconstructed = authority_text.clone();
                let pending: Vec<_> = client
                    .sendable_updates()
                    .iter()
                    .map(|update| {
                        let json = update.changes().to_json();
                        let sender = update.client_id().unwrap();
                        reconstructed = Update::from_changes_json(sender, &json)
                            .unwrap()
                            .changes()
                            .apply(&reconstructed)
                            .unwrap();
                        format!(r#"{{"clientID":"{sender}","changes":{json}}}"#)
                    })
                    .collect();
                assert_eq!(format!("[{}]", pending.join(",")), *queue, "{row}");
                assert_eq!(client.text(), &reconstructed, "{row}");
            }
            _ => panic!("unexpected replay row: {row}"),
        }
    }
    for client in clients {
        assert_eq!(client.text(), authority.text());
        assert_eq!(client.synced_text(), Some(authority.text()));
        assert_eq!(client.synced_version(), authority.version());
        assert!(client.sendable_updates().is_empty());
    }
    assert_eq!(
        authority.text().to_lines(),
        [vec![65, 0xdc01, 33, 0xd802, 10, 90], vec![0xdc03, 33]]
    );
}

#[test]
fn rebases_a_full_history_through_an_identity_as_in_the_pin() {
    let fields: Vec<_> = PINNED.lines().last().unwrap().split('\t').collect();
    let [
        "identity-rebase",
        text,
        peer,
        echo,
        later_peer,
        head,
        tail,
        expected,
    ] = fields.as_slice()
    else {
        panic!("expected a full-history rebase case");
    };
    let mut authority = Authority::new(0, Text::from_json(text).unwrap());
    for (version, pair) in [("b", *peer), ("a", *echo), ("d", *later_peer)]
        .into_iter()
        .enumerate()
    {
        authority.accept_updates_json(version, &[pair]).unwrap();
    }
    let (from, accepted) = authority
        .accept_updates_json(0, &[("a", head), ("a", tail)])
        .unwrap();
    assert_eq!(from, 3);
    let [update] = accepted else {
        panic!("expected one accepted update");
    };
    assert_eq!(update.changes().to_json(), *expected);
}

#[test]
fn rejects_malformed_batches_without_committing_a_valid_prefix() {
    let mut client = Replica::new("a", 7, Text::from_json(r#"["A😀Z"]"#).unwrap());
    let local = Change::new(1..2, Text::from_lines(&[&[0xdc01, 33]]).unwrap());
    client
        .apply_local(ChangeSet::of(4, [local]).unwrap())
        .unwrap();
    let before = client.clone();
    let peer = ("b", r#"[[1,"AB"],3]"#);
    let echo = ("a", r#"[2,[1,"\udc01!"],2]"#);

    type Batch<'a> = &'a [(&'a str, &'a str)];
    let cases: &[(usize, Batch<'_>, ReplicaError)] = &[
        (
            6,
            &[peer],
            ReplicaError::UnexpectedVersion {
                expected: 7,
                received: 6,
            },
        ),
        (
            8,
            &[],
            ReplicaError::UnexpectedVersion {
                expected: 7,
                received: 8,
            },
        ),
        (
            7,
            &[peer, ("b", r#"[5,[0,"\u123"]]"#)],
            ReplicaError::Json(SerializationError::InvalidFormat("UTF-16 change set")),
        ),
        (
            7,
            &[peer, ("a", r#"[1,[1,"\udc01!"],2]"#)],
            ReplicaError::Edit(EditError::MismatchedLength),
        ),
        (
            7,
            &[peer, ("a", r#"[2,[1,"\udc02!"],2]"#)],
            ReplicaError::MismatchedAcknowledgement,
        ),
        (
            7,
            &[peer, echo, ("a", "[6]")],
            ReplicaError::UnexpectedAcknowledgement,
        ),
    ];
    for &(version, wire, error) in cases {
        assert_eq!(client.receive_updates_json(version, wire), Err(error));
        assert_eq!(client.synced_version(), before.synced_version());
        assert_eq!(client.synced_text(), before.synced_text());
        assert_eq!(client.text(), before.text());
        assert_eq!(client.sendable_updates(), before.sendable_updates());
    }
    client.receive_updates_json(7, &[peer, echo]).unwrap();
    assert_eq!(client.synced_version(), 9);
    assert_eq!(client.text().to_json(), r#"["AB\udc01!\ude00Z"]"#);
    assert_eq!(client.synced_text(), Some(client.text()));
    assert!(client.sendable_updates().is_empty());
}

#[test]
fn pinned_acknowledgement_ignores_the_echo_base_length() {
    let original = Text::from_json(r#"["a😀","\ud800"]"#).unwrap();
    let mut client = Replica::new("me", 7, original.clone());
    let local = ChangeSet::from_json(r#"[2,[0,"\udfff"],3]"#).unwrap();
    let visible = local.apply(&original).unwrap();
    client.apply_local(local).unwrap();
    let echo = Update::from_changes_json("me", r#"[2,[0,"u"],4]"#).unwrap();
    let echoes = std::slice::from_ref(&echo);

    let pending = client.sendable_update_snapshot();
    assert_eq!(
        client.receive_updates(7, echoes),
        Err(ReplicaError::Edit(EditError::MismatchedLength)),
    );
    assert_eq!(client.synced_version(), 7);
    assert_eq!(client.synced_text(), Some(&original));
    assert_eq!(client.text(), &visible);
    assert_eq!(client.sendable_updates(), pending.as_slice());

    let receipt = client.receive_pinned_updates(7, echoes).unwrap();
    assert!(!receipt.has_peer_updates);
    assert!(receipt.changes.is_empty());
    assert!(receipt.effects.is_empty());
    assert_eq!(client.synced_version(), 8);
    assert_eq!(client.synced_text(), None);
    assert_eq!(client.text(), &visible);
    assert!(client.sendable_updates().is_empty());

    let invalid_peer = Update::from_changes_json("peer", "[5]").unwrap();
    assert!(matches!(
        client.receive_pinned_updates(8, &[invalid_peer]),
        Err(ReplicaError::Edit(EditError::MismatchedLength)),
    ));
    assert_eq!(
        client.receive_updates(8, &[]),
        Err(ReplicaError::UnknownSyncedText)
    );
    assert_eq!(client.synced_version(), 8);
    assert_eq!(client.synced_text(), None);
    assert_eq!(client.text(), &visible);
    assert!(client.sendable_updates().is_empty());
}

#[test]
fn own_echo_checks_section_boundaries_and_logical_line_breaks() {
    let mut client = Replica::new("a", 0, Text::from_json(r#"["😀"]"#).unwrap());
    client
        .apply_local(ChangeSet::from_json("[[1],[1]]").unwrap())
        .unwrap();
    assert_eq!(
        client.receive_updates_json(0, &[("a", "[[2]]")]),
        Err(ReplicaError::MismatchedAcknowledgement),
    );
    client
        .receive_updates_json(0, &[("a", "[[1],[1]]")])
        .unwrap();
    client
        .apply_local(ChangeSet::from_json(r#"[[0,"\n"]]"#).unwrap())
        .unwrap();
    assert_eq!(
        client.receive_updates_json(1, &[("a", r#"[[0,"",""]]"#)]),
        Err(ReplicaError::MismatchedAcknowledgement),
    );
    // Matching decoded sections does not require matching the JSON spelling.
    client
        .receive_updates_json(1, &[("a", r#"[ [0,"\u000a"] ]"#)])
        .unwrap();
    assert_eq!(client.synced_version(), 2);
    assert_eq!(client.text().to_lines(), [vec![10]]);
    assert_eq!(client.synced_text(), Some(client.text()));
    assert!(client.sendable_updates().is_empty());
}

#[test]
fn a_fully_overwritten_edit_stays_queued_until_echoed() {
    let text = Text::from_json(r#"["A😀Z"]"#).unwrap();
    let mut client = Replica::new("a", 0, text.clone());
    let mut authority = Authority::new(0, text);
    client
        .apply_local(ChangeSet::from_json("[2,[1],1]").unwrap())
        .unwrap();
    let original = client.sendable_updates().to_vec();
    let (from, accepted) = authority
        .accept_updates_json(0, &[("b", "[1,[2],1]")])
        .unwrap();
    client.receive_updates(from, accepted).unwrap();
    assert_eq!(client.text().to_json(), r#"["AZ"]"#);
    let [pending] = client.sendable_updates() else {
        panic!("expected one pending edit")
    };
    assert!(pending.changes().is_empty());
    let (from, accepted) = authority.accept_updates(0, &original).unwrap();
    assert_eq!(from, 1);
    assert_eq!(accepted, client.sendable_updates());
    client.receive_updates(from, accepted).unwrap();
    assert_eq!(client.synced_version(), 2);
    assert_eq!(client.text(), authority.text());
    assert_eq!(client.synced_text(), Some(authority.text()));
    assert!(client.sendable_updates().is_empty());
    assert_eq!(
        authority.accept_updates(0, &original).unwrap(),
        (2, &[][..])
    );
}

#[test]
fn checks_local_length_and_receipt_version_overflow() {
    let mut client = Replica::new("a", usize::MAX, Text::default());
    assert_eq!(
        client.apply_local(ChangeSet::from_json("[1]").unwrap()),
        Err(EditError::MismatchedLength),
    );
    client
        .apply_local(ChangeSet::from_json("[]").unwrap())
        .unwrap();
    assert_eq!(
        client.receive_updates_json(usize::MAX, &[("b", r#"[[0,"\ud800"]]"#)]),
        Err(ReplicaError::VersionOverflow),
    );
    client.receive_updates_json(usize::MAX, &[]).unwrap();
    assert_eq!(client.synced_version(), usize::MAX);
    assert!(client.text().is_empty());
    assert!(client.synced_text().unwrap().is_empty());
    assert!(client.sendable_updates().is_empty());
}
