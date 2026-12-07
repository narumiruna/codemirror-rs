//! Byte-session counterparts of the reset-overlap and publication limit cases
//! in `fixtures/completion_sync_time_utf16.mjs`. These cases need no unit conversion.

use codemirror_autocomplete::session::{
    CompletionConfig, CompletionItem, CompletionSession, SourceId, SourceResult,
};
use codemirror_state::{EditorSelection, EditorState, Transaction};
use std::time::Duration;

const MS: fn(u64) -> Duration = Duration::from_millis;

fn session(state: &EditorState, sync: u64) -> CompletionSession {
    start(state, sync, [SourceId(0), SourceId(1)])
}

fn start(
    state: &EditorState,
    sync: u64,
    sources: impl IntoIterator<Item = SourceId>,
) -> CompletionSession {
    let mut session = CompletionSession::new(
        state,
        CompletionConfig {
            typing_delay: MS(117),
            update_sync_time: MS(sync),
            ..Default::default()
        },
        sources,
    );
    assert!(session.start_completion(MS(0)));
    session
}

fn select(state: &mut EditorState, session: &mut CompletionSession, at: u64, back: bool) {
    let mut tr = Transaction::default().with_selection(EditorSelection::single(2, 2));
    if back {
        tr = tr.with_user_event("delete.backward");
    }
    state.update(tr.clone()).unwrap();
    session.update_after_apply(state, &tr, &tr, MS(at)).unwrap();
}

#[test]
fn reset_retires_buffered_and_unsettled_queries_but_keeps_the_publication_deadline() {
    let mut state = EditorState::new("abcde");
    let mut session = session(&state, 200);
    let old = session.take_queries(MS(50));
    session.finish_query(&old[0], None, MS(51)).unwrap();
    select(&mut state, &mut session, 52, false);
    assert!(old.iter().all(|q| q.is_cancelled()));
    assert!(session.start_completion(MS(53)));
    let new = session.take_queries(MS(103));
    let result = SourceResult::new(2, [CompletionItem::new("pick")]);
    session
        .finish_query(&new[0], Some(result), MS(104))
        .unwrap();
    assert!(!session.finish_query(&old[1], None, MS(105)).unwrap());
    assert_eq!(session.deadline(), Some(MS(251)));
    assert!(session.take_queries(MS(250)).is_empty());
    assert!(session.options().unwrap().is_empty());
    assert!(session.take_queries(MS(251)).is_empty());
    assert_eq!(session.options().unwrap()[0].item.label, "pick");
    assert!(!new[1].is_cancelled());
}

#[test]
fn disabled_refresh_does_not_cancel_the_earlier_publication_callback() {
    let mut state = EditorState::new("");
    let mut session = start(&state, 200, [SourceId(0), SourceId(1), SourceId(2)]);
    let calls = session.take_queries(MS(50));
    let result = |label, valid| {
        Some(
            SourceResult::new(0, [CompletionItem::new(label)]).with_valid_for(move |_, _, _| valid),
        )
    };
    session
        .finish_query(&calls[0], result("alpha", false), MS(51))
        .unwrap();
    session.take_queries(MS(251));
    let tr = state
        .replace_selection("a")
        .unwrap()
        .with_user_event("input.type");
    state.update(tr.clone()).unwrap();
    session
        .update_after_apply(&state, &tr, &tr, MS(252))
        .unwrap();
    session
        .finish_query(&calls[1], result("amber", true), MS(360))
        .unwrap();
    let refresh = session.take_queries(MS(369));
    session
        .finish_query(&calls[2], result("alpine", true), MS(398))
        .unwrap();
    session
        .finish_query(&refresh[0], result("alpha", false), MS(400))
        .unwrap();
    assert_eq!(session.options().unwrap().len(), 3);
    assert_eq!(session.deadline(), Some(MS(560)));
    assert!(session.start_completion(MS(401)));
    let new = session.take_queries(MS(451));
    session
        .finish_query(&new[0], result("another", true), MS(455))
        .unwrap();
    assert!(session.options().unwrap().is_empty());
    assert!(session.take_queries(MS(560)).is_empty());
    assert_eq!(session.options().unwrap()[0].item.label, "another");
    assert_eq!(session.deadline(), None);
}

#[test]
fn timed_close_cancels_buffered_and_unsettled_work_only_after_the_age_limit() {
    for (time, cancelled) in [(1050, false), (1051, true)] {
        let mut state = EditorState::new("abcde");
        let mut session = session(&state, 13);
        let queries = session.take_queries(MS(50));
        for _ in 0..50 {
            select(&mut state, &mut session, 60, true);
        }
        session.finish_query(&queries[0], None, MS(1040)).unwrap();
        assert!(session.close_completion_at(MS(time)));
        assert!(queries.iter().all(|q| q.is_cancelled() == cancelled));
        assert_eq!(
            session.finish_query(&queries[1], None, MS(1052)),
            Ok(!cancelled)
        );
        assert!(session.take_queries(MS(1053)).is_empty());
        assert!(session.options().unwrap().is_empty());
    }
}

#[test]
fn partial_publication_counts_toward_the_slow_query_update_limit() {
    for before in [49, 50] {
        let mut state = EditorState::new("abcde");
        let mut session = session(&state, 13);
        let queries = session.take_queries(MS(50));
        for _ in 0..before {
            select(&mut state, &mut session, 60, true);
        }
        session.finish_query(&queries[0], None, MS(1040)).unwrap();
        session.take_queries(MS(1053));
        assert_eq!(queries[1].is_cancelled(), before == 50);
        if before == 49 {
            select(&mut state, &mut session, 1054, true);
        }
        assert!(queries[1].is_cancelled());
        assert!(!session.finish_query(&queries[1], None, MS(1055)).unwrap());
        assert_eq!(
            session.deadline(),
            Some(MS(if before == 49 { 1171 } else { 1170 }))
        );
    }
}
