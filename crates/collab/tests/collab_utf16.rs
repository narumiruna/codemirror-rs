use codemirror_collab::utf16::{Replica, ReplicaError, Update};
use codemirror_state::{
    EditError, SerializationError,
    utf16::{Change, ChangeSet, Text},
};

#[test]
fn replays_pinned_collaboration_on_different_surrogate_halves() {
    let mut rows = include_str!("fixtures/collab_utf16.tsv").lines();
    let first: Vec<_> = rows.next().unwrap().split('\t').collect();
    let ["start", version, text] = first.as_slice() else {
        panic!("expected a start row");
    };
    let start = version.parse::<usize>().unwrap();
    let mut authority = Text::from_json(text).unwrap();
    let mut accepted = Vec::new();
    let mut clients = [
        Replica::new("a", start, authority.clone()),
        Replica::new("b", start, authority.clone()),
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
            ["accept", version, id, expected] => {
                let version = version.parse::<usize>().unwrap();
                assert_eq!(version, start + accepted.len());
                let sender = &clients[index(id)];
                let head = &sender.sendable_updates()[0];
                assert_eq!(head.client_id(), *id);
                let submitted = head.changes().to_json();
                let json = if sender.synced_version() == version {
                    assert_eq!(submitted, *expected);
                    submitted
                } else {
                    // Stale submission handling belongs to the host. This is
                    // the result of the pinned authority's rebaseUpdates call.
                    assert!(sender.synced_version() < version);
                    assert_ne!(submitted, *expected);
                    (*expected).to_owned()
                };
                authority = Update::from_changes_json(*id, &json)
                    .unwrap()
                    .changes()
                    .apply(&authority)
                    .unwrap();
                accepted.push((*id, json));
            }
            ["receive", id, from, count] => {
                let from = from.parse::<usize>().unwrap();
                let count = count.parse::<usize>().unwrap();
                let offset = from - start;
                let wire: Vec<_> = accepted[offset..offset + count]
                    .iter()
                    .map(|(sender, json)| (*sender, json.as_str()))
                    .collect();
                clients[index(id)]
                    .receive_updates_json(from, &wire)
                    .unwrap();
            }
            ["replica", id, version, confirmed, visible, queue] => {
                let client = &clients[index(id)];
                assert_eq!(client.client_id(), *id);
                assert_eq!(client.synced_version().to_string(), *version, "{row}");
                assert_eq!(client.synced_text().to_json(), *confirmed, "{row}");
                assert_eq!(client.text().to_json(), *visible, "{row}");
                let mut reconstructed = client.synced_text().clone();
                let pending: Vec<_> = client
                    .sendable_updates()
                    .iter()
                    .map(|update| {
                        let json = update.changes().to_json();
                        let sender = update.client_id();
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
        assert_eq!(client.text(), &authority);
        assert_eq!(client.synced_text(), &authority);
        assert_eq!(client.synced_version(), start + accepted.len());
        assert!(client.sendable_updates().is_empty());
    }
    assert_eq!(
        authority.to_lines(),
        [vec![65, 0xdc01, 33, 0xd802, 10, 90], vec![0xdc03]]
    );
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
    assert_eq!(client.text(), client.synced_text());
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
    assert_eq!(client.text(), client.synced_text());
    assert!(client.sendable_updates().is_empty());
}

#[test]
fn a_fully_overwritten_edit_stays_queued_until_echoed() {
    let mut client = Replica::new("a", 0, Text::from_json(r#"["A😀Z"]"#).unwrap());
    client
        .apply_local(ChangeSet::from_json("[2,[1],1]").unwrap())
        .unwrap();
    client
        .receive_updates_json(0, &[("b", "[1,[2],1]")])
        .unwrap();
    assert_eq!(client.text().to_json(), r#"["AZ"]"#);
    let [pending] = client.sendable_updates() else {
        panic!("expected one pending edit")
    };
    assert!(pending.changes().is_empty());
    let wire = pending.changes().to_json();
    client.receive_updates_json(1, &[("a", &wire)]).unwrap();
    assert_eq!(client.synced_version(), 2);
    assert_eq!(client.text(), client.synced_text());
    assert!(client.sendable_updates().is_empty());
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
    assert!(client.synced_text().is_empty());
    assert!(client.sendable_updates().is_empty());
}
