use std::time::Duration;

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Text, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionSession, CompletionStatus, SourceId,
        SourceResult, picked_completion,
    },
};

fn step() -> (EditorState, CompletionSession) {
    let state = EditorState::create_from_text(
        Text::new("é a"),
        Some(EditorSelection::single(4, 4)),
        Extension::default(),
    )
    .unwrap();
    let mut session = CompletionSession::new(
        &state,
        CompletionConfig {
            interaction_delay: Duration::from_secs(4),
            ..CompletionConfig::default()
        },
        [SourceId(1), SourceId(2)],
    );
    assert!(session.start_completion(Duration::ZERO));
    let due = session.deadline().unwrap();
    let [fast, slow] = session.take_queries(due).try_into().unwrap();
    assert!(
        session
            .finish_query(
                &fast,
                Some(
                    SourceResult::new(
                        3,
                        vec![CompletionItem::new("alpha"), CompletionItem::new("alpine")]
                    )
                    .with_valid_for(|text, _, _| text.starts_with('a'))
                ),
                due
            )
            .unwrap()
    );
    let next = session.deadline().unwrap();
    assert!(session.take_queries(next).is_empty());
    assert_eq!(session.status(), CompletionStatus::Pending);
    let partial = session.popup().unwrap();
    assert_eq!(
        (partial.anchor, partial.disabled, partial.rows.len()),
        (3, false, 2)
    );
    assert_eq!(partial.rows[0].item.label, "alpha");
    assert!(partial.rows[0].selected);
    assert_eq!(partial.rows[0].match_ranges, std::slice::from_ref(&(0..1)));
    assert!(
        session
            .finish_query(
                &slow,
                Some(SourceResult::new(3, vec![CompletionItem::new("atom")])),
                next
            )
            .unwrap()
    );
    (state, session)
}

#[test]
fn retained_rows_map_the_anchor_but_do_not_restore_retired_sources() {
    let (mut state, mut session) = step();
    let popup = session.popup().unwrap();
    assert!(!popup.disabled);
    let live = popup
        .rows
        .iter()
        .find(|row| row.item.label == "alpine")
        .unwrap()
        .id;
    let retired = popup
        .rows
        .iter()
        .find(|row| row.item.label == "atom")
        .unwrap()
        .id;
    let now = Duration::from_millis(151);
    assert!(
        session.accept(live, now).unwrap().is_none(),
        "keyboard delay"
    );
    let change = Transaction::new(
        ChangeSet::new(vec![Change::new(0..0, "🦀 "), Change::new(4..4, "l")]).unwrap(),
    )
    .with_user_event("input.type");
    state.update(change.clone()).unwrap();
    session
        .update_after_apply(&state, &change, &change, now)
        .unwrap();

    let stale = session.popup().unwrap();
    assert_eq!((stale.anchor, stale.disabled), (8, true));
    assert_eq!(
        stale
            .rows
            .iter()
            .map(|row| row.item.label.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "alpine", "atom"]
    );
    assert_eq!(stale.rows[2].id, retired);
    assert!(session.options().unwrap().is_empty());
    assert!(session.selected().is_none());
    assert!(session.accept_pointer(retired).unwrap().is_none());
    let picked = session
        .accept_pointer(live)
        .unwrap()
        .expect("the live source still has a valid range");
    assert_eq!(
        picked.annotation(picked_completion()).unwrap().label,
        "alpine"
    );
    assert_eq!(picked.user_event(), Some("input.complete"));
    state.update(picked.clone()).unwrap();
    session
        .update_after_apply(&state, &picked, &picked, now)
        .unwrap();
    assert_eq!(state.text().as_str(), "🦀 é alpine");
    assert!(session.popup().is_none());
}
