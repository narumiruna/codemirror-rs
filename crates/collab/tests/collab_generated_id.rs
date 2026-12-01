use codemirror_collab::{CollabConfig, Update, collab, get_client_id, sendable_updates};
use codemirror_state::{Change, ChangeSet, EditorState, Extension, Transaction};

#[test]
fn generated_id_is_canonical_base36_and_reused_on_attachment() {
    let extension = collab(CollabConfig::default());
    let editor = EditorState::with_extensions("x", extension.clone()).unwrap();
    let id = get_client_id(&editor).unwrap();
    assert!((1..=6).contains(&id.len()), "{id}");
    assert!(
        id.bytes()
            .all(|ch| ch.is_ascii_digit() || ch.is_ascii_lowercase()),
        "{id}"
    );
    assert!(id == "0" || !id.starts_with('0'), "{id}");
    assert!(
        u32::from_str_radix(&id, 36).unwrap() < 1_000_000_000,
        "{id}"
    );

    let copied = EditorState::with_extensions("x", extension.clone()).unwrap();
    assert_eq!(get_client_id(&copied).unwrap(), id);
    let combined = EditorState::with_extensions(
        "x",
        Extension::group([extension.clone(), collab(CollabConfig::default())]),
    )
    .unwrap();
    assert_eq!(get_client_id(&combined).unwrap(), id);

    let mut attached = EditorState::new("x");
    assert_eq!(get_client_id(&attached).unwrap(), "");
    attached
        .update(
            Transaction::new(ChangeSet::single(Change::new(1..1, "!")).unwrap())
                .with_effects([extension.append()]),
        )
        .unwrap();
    assert_eq!(get_client_id(&attached).unwrap(), id);
    attached
        .update(Transaction::new(
            ChangeSet::single(Change::new(2..2, "?")).unwrap(),
        ))
        .unwrap();
    let updates = sendable_updates(&attached).unwrap();
    assert_eq!(
        updates.iter().map(Update::client_id).collect::<Vec<_>>(),
        ["", id.as_str()]
    );
}

#[test]
fn explicit_ids_override_generated_defaults_without_reformatting() {
    let default = collab(CollabConfig::default());
    for id in ["Peer-🦊", ""] {
        let extensions = Extension::group([default.clone(), collab(CollabConfig::new(id, 0))]);
        let state = EditorState::with_extensions("x", extensions).unwrap();
        assert_eq!(get_client_id(&state).unwrap(), id);
    }
}
