use codemirror_collab::utf16::{
    Authority, AuthorityError, AuthorityUpdate, ClientId, Collab, CollabConfig, Replica,
    ReplicaError, Update, collab, collab_state, get_client_id, get_client_id_lossless,
    get_synced_version, rebase_pinned_updates, rebase_updates_mixed, receive_pinned_updates,
    receive_updates, sendable_updates,
};
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{
        ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionSpec,
    },
};

fn decode_units(wire: &str) -> Vec<u16> {
    wire.split(',')
        .map(|unit| u16::from_str_radix(unit, 16).unwrap())
        .collect()
}

fn one_edit(wire: &str) -> ChangeSet {
    ChangeSet::from_json(&wire[1..wire.len() - 1]).unwrap()
}

fn assert_queue(updates: &[Update], ids: &str, changes: &str, name: &str) {
    let ids: Vec<_> = ids
        .split(';')
        .filter(|id| !id.is_empty())
        .map(decode_units)
        .collect();
    let actual_ids: Vec<_> = updates
        .iter()
        .map(|u| u.client_id_lossless().to_units())
        .collect();
    let wire: Vec<_> = updates.iter().map(|u| u.changes().to_json()).collect();
    assert_eq!(actual_ids, ids, "{name} queue IDs");
    assert_eq!(
        format!("[{}]", wire.join(",")),
        changes,
        "{name} queue changes"
    );
}

fn config(id: ClientId, version: usize) -> CollabConfig {
    CollabConfig::default()
        .with_client_id(id)
        .with_start_version(version)
}

fn description(update: &Update) -> AuthorityUpdate<'_> {
    AuthorityUpdate::DescriptionWithClientId {
        client_id: update.client_id_lossless(),
        changes: update.changes().desc(),
    }
}

fn editor(extension: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        extension,
    )
}

#[test]
fn replays_pinned_client_ids_without_collapsing_surrogates() {
    for row in include_str!("fixtures/collab_utf16_client_id.tsv").lines() {
        let fields: Vec<_> = row.split('\t').collect();
        let [
            name,
            base,
            local_id,
            peer_id,
            local_wire,
            peer_wire,
            doc,
            version,
            result_id,
            queue_ids,
            queue_wire,
            rebase_ids,
            rebase_wire,
            described_wire,
        ] = fields.as_slice()
        else {
            panic!("malformed client ID oracle: {row}");
        };
        let base = base.parse().unwrap();
        let version = version.parse::<usize>().unwrap();
        let local_id = ClientId::from_units(&decode_units(local_id));
        let peer_units = decode_units(peer_id);
        let peer_state = editor(collab(config(ClientId::from_units(&peer_units), base)))
            .unwrap()
            .update(&one_edit(peer_wire), None)
            .unwrap()
            .state;
        let over = &sendable_updates(peer_state.context()).unwrap();
        let peer = &over[0];
        assert_eq!(peer.client_id_lossless().to_units(), peer_units);
        assert_eq!(
            peer.client_id(),
            String::from_utf16(&peer_units).ok().as_deref()
        );
        assert_eq!(
            get_client_id_lossless(peer_state.context())
                .unwrap()
                .to_units(),
            peer_units
        );
        let local_edit = one_edit(local_wire);
        let expected = format!(r#"["{doc}"]"#);

        let state = editor(collab(config(local_id.clone(), base)))
            .unwrap()
            .update(&local_edit, None)
            .unwrap()
            .state;
        let pending = sendable_updates(state.context()).unwrap();
        let result = receive_pinned_updates(&state, base, over)
            .unwrap()
            .apply(&state)
            .unwrap()
            .state;
        assert_eq!(
            result.text().to_json(),
            expected,
            "{name} installed receipt"
        );
        assert_eq!(get_synced_version(result.context()).unwrap(), version);
        assert_eq!(
            get_client_id_lossless(result.context()).unwrap().to_units(),
            decode_units(result_id)
        );
        assert_queue(
            &sendable_updates(result.context()).unwrap(),
            queue_ids,
            queue_wire,
            name,
        );
        assert_eq!(pending[0].client_id_lossless(), &local_id);
        let origin = pending[0].origin_context().unwrap();
        assert_eq!(
            origin.start_revision().unwrap().client_id_lossless(),
            &local_id
        );
        let revision = origin.revision().unwrap();
        assert_eq!(revision.client_id_lossless(), &local_id);
        assert_eq!(revision.client_id(), local_id.as_str());
        assert_eq!(
            revision.sendable_updates()[0].client_id_lossless(),
            &local_id
        );

        let fixed = Collab::new_with_client_id(local_id.clone(), base);
        let state = EditorState::new_with_config(
            TextInput::Units(&[]),
            EditorSelection::single(0, 0),
            fixed.install(Default::default()),
        )
        .unwrap()
        .update(&local_edit, None)
        .unwrap()
        .state;
        let result = fixed
            .receive_pinned_updates(&state, base, over)
            .unwrap()
            .apply(&state)
            .unwrap()
            .state;
        let fixed_replica = fixed.state(&result).unwrap().unwrap();
        assert_eq!(fixed_replica.client_id_lossless(), &local_id);
        assert_eq!(
            fixed_replica.text().to_json(),
            expected,
            "{name} fixed receipt"
        );
        assert_eq!(fixed_replica.synced_version(), version);
        assert_queue(
            fixed_replica.sendable_updates(),
            queue_ids,
            queue_wire,
            name,
        );

        let mut replica =
            Replica::new_with_client_id(local_id, base, Text::from_json(r#"[""]"#).unwrap());
        replica.apply_local(local_edit).unwrap();
        let receipt = replica.receive_pinned_updates(base, over).unwrap();
        assert_eq!(receipt.has_peer_updates, *name == "distinct");
        assert_eq!(
            replica.text().to_json(),
            expected,
            "{name} standalone receipt"
        );
        assert_eq!(replica.synced_version(), version);
        assert_queue(replica.sendable_updates(), queue_ids, queue_wire, name);

        let rebased = rebase_pinned_updates(&pending, &[AuthorityUpdate::Full(peer)]).unwrap();
        assert_queue(&rebased, rebase_ids, rebase_wire, name);
        let described = rebase_pinned_updates(&pending, &[description(peer)]).unwrap();
        assert_queue(&described, rebase_ids, described_wire, name);
    }
}

#[test]
fn checked_defaults_use_exact_ids_and_keep_echo_validation() {
    let me = ClientId::from_units(&[0xd800]);
    let peer = ClientId::from_units(&[0xd801]);
    let a = ChangeSet::from_json(r#"[[0,"A"]]"#).unwrap();
    let b = ChangeSet::from_json(r#"[[0,"B"]]"#).unwrap();
    let mut replica =
        Replica::new_with_client_id(me.clone(), 0, Text::from_json(r#"[""]"#).unwrap());
    replica.apply_local(a).unwrap();
    assert_eq!(replica.client_id(), None);
    let echo = Update::new_with_client_id(me.clone(), b.clone());
    let concurrent = Update::new_with_client_id(peer.clone(), b);
    assert_eq!(
        replica.receive_updates(0, std::slice::from_ref(&echo)),
        Err(ReplicaError::MismatchedAcknowledgement)
    );
    let mut authority = Authority::new(0, replica.synced_text().unwrap().clone());
    assert_eq!(
        authority.accept_updates(
            0,
            &[replica.sendable_updates()[0].clone(), concurrent.clone()]
        ),
        Err(AuthorityError::MixedClientIds)
    );
    let (_, accepted) = authority
        .accept_updates(0, std::slice::from_ref(&concurrent))
        .unwrap();
    assert_eq!(accepted[0].client_id_lossless(), &peer);
    let (_, accepted) = authority
        .accept_updates(0, replica.sendable_updates())
        .unwrap();
    assert_eq!(accepted[0].client_id_lossless(), &me);
    assert_eq!(accepted[0].changes().to_json(), r#"[1,[0,"A"]]"#);
    let rebased =
        rebase_updates_mixed(replica.sendable_updates(), &[description(&concurrent)]).unwrap();
    assert_eq!(rebased, accepted);
    let received = replica
        .receive_updates_with_effects(0, authority.updates_since(0).unwrap())
        .unwrap();
    assert!(received.has_peer_updates);
    assert_eq!(replica.synced_version(), 2);
    assert_eq!(replica.text().to_json(), r#"["BA"]"#);
    assert!(replica.sendable_updates().is_empty());
}

#[test]
fn keeps_a_former_lossless_id_reserved_for_checked_receipts() {
    let old_id = ClientId::from_units(&[0xd800]);
    let new_id = ClientId::from_units(&[0xd801]);
    let slot = Compartment::new();
    let state = editor(slot.of(collab(config(old_id.clone(), 0)))).unwrap();
    let edit = ChangeSet::from_json(r#"[[0,"A"]]"#).unwrap();
    let edited = state.update(&edit, None).unwrap().state;
    let state = edited
        .resolve_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(collab(config(new_id.clone(), 0)))],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&edited)
        .unwrap()
        .state;
    assert_eq!(get_client_id_lossless(state.context()).unwrap(), new_id);
    let pending = sendable_updates(state.context()).unwrap();
    assert_eq!(pending[0].client_id_lossless(), &old_id);
    let after_echo = receive_updates(&state, 0, &pending)
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    let identity = ChangeSet::of(1, []).unwrap();
    let prior = Update::new_with_client_id(old_id, identity.clone());
    assert!(matches!(
        receive_updates(&after_echo, 1, std::slice::from_ref(&prior)),
        Err(ReplicaError::UnexpectedAcknowledgement)
    ));
    // U+FFFD remains a peer, and the opt-in pinned path also treats an
    // old owner's ID as a peer once there is no matching queue head.
    assert!(receive_updates(&after_echo, 1, &[Update::new("\u{fffd}", identity)]).is_ok());
    assert!(receive_pinned_updates(&after_echo, 1, &[prior]).is_ok());
}

#[test]
fn merges_equivalent_ids_and_rejects_conflicting_configurations() {
    let pair = ClientId::from_units(&[0xd83d, 0xde00]);
    let first = ClientId::from_units(&[0xd800]);
    let second = ClientId::from_units(&[0xd801]);
    let merge = |a, b| editor(Extension::group([collab(a), collab(b)]));
    let merged = merge(CollabConfig::new("😀", 0), config(pair.clone(), 0)).unwrap();
    assert_eq!(get_client_id(merged.context()).as_deref(), Ok("😀"));
    assert_eq!(get_client_id_lossless(merged.context()).unwrap(), pair);
    let merged = merge(config(first.clone(), 0), config(first.clone(), 0)).unwrap();
    assert_eq!(
        get_client_id(merged.context()),
        Err(ConfigurationError::InvalidFieldData)
    );
    assert_eq!(get_client_id_lossless(merged.context()).unwrap(), first);
    for other in [second, ClientId::from("\u{fffd}")] {
        assert!(matches!(
            merge(config(first.clone(), 0), config(other, 0)),
            Err(EditError::Configuration(
                ConfigurationError::InvalidFieldData
            ))
        ));
    }
    let mut overridden = config(first, 0);
    overridden.client_id = Some(String::new());
    let merged = merge(CollabConfig::new("", 0), overridden).unwrap();
    assert_eq!(
        get_client_id_lossless(merged.context()).unwrap(),
        ClientId::default()
    );

    let generated = collab(CollabConfig::default().with_client_id(None));
    let first = editor(generated.clone()).unwrap();
    let second = editor(generated).unwrap();
    let id = get_client_id_lossless(first.context()).unwrap();
    assert_eq!(id, get_client_id_lossless(second.context()).unwrap());
    assert_eq!(
        &id,
        collab_state(&first).unwrap().unwrap().client_id_lossless()
    );
    assert!(u32::from_str_radix(id.as_str().unwrap(), 36).is_ok_and(|value| value < 1_000_000_000));
}
