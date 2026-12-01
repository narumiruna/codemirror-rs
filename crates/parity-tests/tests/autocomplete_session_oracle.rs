use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    Change, ChangePermission, ChangeSet, EditError, EditorSelection, EditorState, Extension,
    READ_ONLY, StateEffectType, Transaction,
    autocomplete::{
        SectionRank, Snippet, insert_completion_text,
        session::{
            CompletionConfig, CompletionItem, CompletionQuery, CompletionSession, CompletionStatus,
            CompletionStep, SourceId, SourceResult, activate_on_completion,
            compare_completion_ties, picked_completion,
        },
        start_snippet,
    },
    change_filter, transaction_filter,
    view::EditorView,
};
use serde_json::{Value, json};

const A: SourceId = SourceId(1);
const B: SourceId = SourceId(2);
const C: SourceId = SourceId(3);

#[test]
fn state_reactivation_options_allow_reusing_one_provider_but_conflict_atomically() {
    let provider = activate_on_completion(|_| true);
    let mut state =
        EditorState::with_extensions("a", Extension::group([provider.clone(), provider])).unwrap();
    let conflict = activate_on_completion(|_| false);
    assert_eq!(
        state.update(Transaction::default().with_effects([conflict.append()])),
        Err(EditError::Configuration(
            codemirror_rs::ConfigurationError::InvalidFieldData
        )),
    );
    assert_eq!(state.text().as_str(), "a");
}

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

fn row(name: &str) -> Value {
    include_str!("fixtures/autocomplete_session.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["case"] == name)
        .expect("case in pinned browser fixture")
}

fn snapshot(query: &CompletionQuery) -> Value {
    json!([
        query.state().text().as_str(),
        query.position,
        query.explicit
    ])
}

fn labels(session: &CompletionSession) -> Vec<String> {
    session
        .options()
        .unwrap()
        .into_iter()
        .map(|option| {
            option
                .item
                .display_label
                .as_ref()
                .unwrap_or(&option.item.label)
                .clone()
        })
        .collect()
}

fn read(session: &CompletionSession) -> [Value; 3] {
    [
        match session.status() {
            CompletionStatus::Inactive => Value::Null,
            CompletionStatus::Pending => json!("pending"),
            CompletionStatus::Active => json!("active"),
        },
        json!(labels(session)),
        json!(
            session
                .selected_completion()
                .unwrap()
                .map(|o| &o.item.label)
        ),
    ]
}

fn mount(extension: Extension) -> EditorView<()> {
    let mut state = EditorState::with_extensions("é foo", extension).unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(6, 6)))
        .unwrap();
    EditorView::new(state)
}

fn session(
    view: &EditorView<()>,
    sources: impl IntoIterator<Item = SourceId>,
) -> CompletionSession {
    let config = CompletionConfig {
        activate_on_typing: false,
        typing_delay: ms(25),
        update_sync_time: ms(10),
        interaction_delay: ms(75),
        select_on_open: true,
        match_mode: Default::default(),
    };
    let mut session = CompletionSession::new(view.state(), config, sources);
    session.start(true, ms(0));
    session
}

fn apply(
    view: &mut EditorView<()>,
    session: &mut CompletionSession,
    proposal: &Transaction,
    now: Duration,
) -> Result<(), EditError> {
    let mut accepted = None;
    view.update_checked(
        proposal.clone(),
        (),
        |resolved| {
            accepted = Some(resolved.clone());
            Ok(())
        },
        |_| (None, ()),
    )?;
    session
        .update_after_apply(view.state(), proposal, &accepted.unwrap(), now)
        .map(|_| ())
}

fn type_text(
    view: &mut EditorView<()>,
    session: &mut CompletionSession,
    text: &str,
    now: Duration,
) {
    let pos = view.state().selection().main().head();
    let caret = pos + text.len();
    let tx = Transaction::new(ChangeSet::single(Change::new(pos..pos, text)).unwrap())
        .with_selection(EditorSelection::single(caret, caret))
        .with_user_event("input.type");
    apply(view, session, &tx, now).unwrap();
}

#[test]
fn page_navigation_falls_back_to_one_row_without_a_tooltip_view() {
    for line in include_str!("fixtures/autocomplete_page_navigation.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let config = CompletionConfig {
            interaction_delay: Duration::ZERO,
            select_on_open: false,
            ..CompletionConfig::default()
        };
        let state = EditorState::new("");
        let mut session = CompletionSession::new(&state, config, [A]);
        session.start(true, ms(0));
        let [query] = session.take_queries(ms(50)).try_into().unwrap();
        let items: Vec<_> = expected["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|label| CompletionItem::new(label.as_str().unwrap()))
            .collect();
        session
            .finish_query(&query, Some(SourceResult::new(0, items)), ms(50))
            .unwrap();
        assert_eq!(session.status(), CompletionStatus::Active);
        assert_eq!(json!(labels(&session)), expected["options"]);
        for step in expected["steps"].as_array().unwrap() {
            let from = step["from"].as_u64().map(|index| index as usize);
            session.set_selected_completion(from).unwrap();
            let handled = session
                .move_selection(
                    step["forward"].as_bool().unwrap(),
                    CompletionStep::Page(step["visible"].as_u64().unwrap() as usize),
                    ms(50),
                )
                .unwrap();
            assert_eq!(json!(handled), step["handled"]);
            assert_eq!(
                json!(session.selected_completion_index().unwrap()),
                step["to"],
                "{}: {step}",
                expected["mode"],
            );
        }
    }
}

#[test]
fn reranking_keeps_selection_only_when_it_was_not_at_the_default_index() {
    for line in include_str!("fixtures/autocomplete_selection_reset.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let select_on_open = expected["selectOnOpen"].as_bool().unwrap();
        let mut state = EditorState::new("前 a");
        let end = state.text().len();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(end, end)))
            .unwrap();
        let mut view = EditorView::new(state);
        let config = CompletionConfig {
            select_on_open,
            ..CompletionConfig::default()
        };
        let mut session = CompletionSession::new(view.state(), config, [A]);
        let check = |session: &CompletionSession, step: &str| {
            let [status, labels, selected] = read(session);
            let index = session.selected_completion_index().unwrap();
            assert_eq!(
                json!([status, labels, index, selected]),
                expected[step],
                "selectOnOpen={select_on_open}, step={step}"
            );
        };

        assert!(session.start_completion(ms(0)));
        let [query] = session.take_queries(ms(50)).try_into().unwrap();
        assert_eq!(json!([snapshot(&query)]), expected["calls"]);
        let result = SourceResult::new(
            end - 1,
            vec![CompletionItem::new("aa"), CompletionItem::new("ab")],
        )
        .with_valid_for_regex("[a-z]*")
        .unwrap();
        assert!(session.finish_query(&query, Some(result), ms(50)).unwrap());
        check(&session, "opened");
        assert!(session.set_selected_completion(Some(1)).unwrap());
        check(&session, "selected");
        type_text(&mut view, &mut session, "b", ms(51));
        check(&session, "narrowed");
        let backspace = Transaction::new(ChangeSet::single(Change::new(end..end + 1, "")).unwrap())
            .with_selection(EditorSelection::single(end, end))
            .with_user_event("delete.backward");
        apply(&mut view, &mut session, &backspace, ms(52)).unwrap();
        check(&session, "restored");
        assert_eq!(session.deadline(), None);
    }
}

#[test]
fn refreshed_results_keep_the_manual_selection_only_with_shared_items() {
    for line in include_str!("fixtures/autocomplete_refresh_selection.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let select_on_open = expected["selectOnOpen"].as_bool().unwrap();
        let reuse_options = expected["reuseOptions"].as_bool().unwrap();
        let config = CompletionConfig {
            select_on_open,
            typing_delay: ms(25),
            interaction_delay: Duration::ZERO,
            ..CompletionConfig::default()
        };
        let mut state = EditorState::new("前 a");
        let end = state.text().len();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(end, end)))
            .unwrap();
        let mut view = EditorView::new(state);
        let mut session = CompletionSession::new(view.state(), config, [A]);
        let check = |session: &CompletionSession, step: &str| {
            let [status, labels, selected] = read(session);
            let index = session.selected_completion_index().unwrap();
            assert_eq!(
                json!([status, labels, index, selected]),
                expected[step],
                "selectOnOpen={select_on_open}, reuseOptions={reuse_options}, step={step}"
            );
        };
        let options: Arc<[_]> = ["abacus", "apple", "apricot"]
            .map(CompletionItem::new)
            .into();
        assert!(session.start_completion(ms(0)));
        let [first] = session.take_queries(ms(50)).try_into().unwrap();
        session
            .finish_query(
                &first,
                Some(SourceResult::new(end - 1, options.clone())),
                ms(50),
            )
            .unwrap();
        check(&session, "opened");
        assert!(session.set_selected_completion(Some(2)).unwrap());
        let old_id = session.selected().unwrap();
        check(&session, "selected");
        type_text(&mut view, &mut session, "p", ms(51));
        check(&session, "pending");
        let [refresh] = session.take_queries(ms(76)).try_into().unwrap();
        assert_eq!(
            json!([snapshot(&first), snapshot(&refresh)]),
            expected["calls"]
        );
        let refreshed_options = if reuse_options {
            options
        } else {
            Arc::from(options.as_ref())
        };
        session
            .finish_query(
                &refresh,
                Some(SourceResult::new(end - 1, refreshed_options)),
                ms(76),
            )
            .unwrap();
        assert!(session.accept(old_id, ms(76)).unwrap().is_none());
        check(&session, "refreshed");
        let pick = session.accept_selected(ms(76)).unwrap();
        assert_eq!(json!(pick.is_some()), expected["picked"]);
        if let Some(tx) = pick {
            apply(&mut view, &mut session, &tx, ms(76)).unwrap();
        }
        assert_eq!(json!(view.state().text().as_str()), expected["doc"]);
    }
}

#[test]
fn explicit_start_supersedes_a_running_query_without_cancelling_it() {
    for line in include_str!("fixtures/autocomplete_restart_running.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let explicit = name == "explicit_result";
        let empty = name == "implicit_empty";
        let mut state = EditorState::new(if explicit { "前 f" } else { "前 " });
        let end = state.text().len();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(end, end)))
            .unwrap();
        let mut view = EditorView::new(state);
        let typing_delay = ms(row["typingDelay"].as_u64().unwrap());
        let config = CompletionConfig {
            typing_delay,
            ..CompletionConfig::default()
        };
        let mut session = CompletionSession::new(view.state(), config, [A]);
        let start = if explicit {
            assert!(session.start_completion(ms(0)));
            ms(50)
        } else {
            type_text(&mut view, &mut session, "f", ms(0));
            typing_delay
        };
        let [first] = session.take_queries(start).try_into().unwrap();
        let mut calls = vec![snapshot(&first)];
        let status = |session: &CompletionSession| json!(read(session)[..2]);
        let restart = start + ms(1);
        assert_eq!(json!(session.start_completion(restart)), row["handled"]);
        assert_eq!(
            json!(first.is_cancelled()),
            row["whileRunning"]["aborted"],
            "{name}"
        );
        assert_eq!(session.deadline(), None, "{name}");
        let reply = restart + typing_delay;
        calls.extend(session.take_queries(reply).iter().map(snapshot));
        assert_eq!(json!(calls), row["whileRunning"]["calls"], "{name}");
        assert_eq!(status(&session), row["whileRunning"]["status"], "{name}");

        let old = (!empty).then(|| SourceResult::new(4, [CompletionItem::new("fox")]));
        assert!(session.finish_query(&first, old, reply).unwrap());
        let next = if empty {
            assert_eq!(session.deadline(), None, "{name}");
            assert_eq!(status(&session), row["afterReply"]["status"], "{name}");
            assert_eq!(json!(calls), row["afterReply"]["calls"], "{name}");
            let typed = reply + typing_delay;
            calls.extend(session.take_queries(typed).iter().map(snapshot));
            assert_eq!(
                json!(calls),
                row["afterReply"]["callsAfterWaiting"],
                "{name}"
            );
            type_text(&mut view, &mut session, "o", typed);
            let due = session.deadline().unwrap();
            assert_eq!(
                json!([(due - typed).as_millis()]),
                row["nextDelays"],
                "{name}"
            );
            assert!(session.take_queries(due - ms(1)).is_empty());
            due
        } else {
            assert_eq!(session.deadline(), Some(reply), "{name}");
            reply
        };
        let [fresh] = session.take_queries(next).try_into().unwrap();
        calls.push(snapshot(&fresh));
        if !empty {
            assert_eq!(
                json!({"calls": calls, "status": status(&session)}),
                row["afterReply"],
                "{name}"
            );
        }
        assert_eq!(json!(calls), row["calls"], "{name}");
        let result = SourceResult::new(4, [CompletionItem::new("follow")]);
        assert!(session.finish_query(&fresh, Some(result), next).unwrap());
        assert_eq!(status(&session), row["final"], "{name}");
        assert_eq!(session.deadline(), None, "{name}");
    }
}

#[test]
fn retry_publication_wakes_a_restarted_peer_with_the_explicit_delay() {
    check_provider_restart("retry_publication");
}

#[test]
fn scheduled_publication_wakes_a_restarted_peer_with_the_typing_delay() {
    check_provider_restart("scheduled_publication");
}

#[test]
fn superseded_empty_replies_do_not_schedule_each_other() {
    check_provider_restart("both_empty");
}

fn check_provider_restart(name: &str) {
    let row = include_str!("fixtures/autocomplete_restart_providers.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let typing_delay = ms(row["typingDelay"].as_u64().unwrap());
    let sync = ms(row["updateSyncTime"].as_u64().unwrap());
    let scheduled = name == "scheduled_publication";
    let both_empty = name == "both_empty";
    let mut state = EditorState::new("前 ");
    let end = state.text().len();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(end, end)))
        .unwrap();
    let mut view = EditorView::new(state);
    let config = CompletionConfig {
        typing_delay,
        update_sync_time: sync,
        ..CompletionConfig::default()
    };
    let mut session = CompletionSession::new(view.state(), config, [A, B]);
    let observe = |session: &CompletionSession, queries: &[CompletionQuery]| {
        let calls: Vec<_> = queries
            .iter()
            .map(|q| {
                json!([
                    if q.source() == A { "primary" } else { "late" },
                    q.state().text().as_str(),
                    q.position,
                    q.explicit,
                ])
            })
            .collect();
        let aborts = queries.iter().filter(|q| q.is_cancelled()).count();
        json!({"calls": calls, "state": read(session), "aborts": aborts})
    };
    let delays = |session: &CompletionSession, now| {
        json!(
            session
                .deadline()
                .map(|due| (due - now).as_millis())
                .as_slice()
        )
    };
    let result = |label| Some(SourceResult::new(4, [CompletionItem::new(label)]));

    type_text(&mut view, &mut session, "f", ms(0));
    let mut now = typing_delay;
    let mut queries = session.take_queries(now);
    let [primary, late] = queries.clone().try_into().unwrap();
    if scheduled {
        assert!(session.finish_query(&primary, result("fox"), now).unwrap());
        now += sync;
        assert!(session.take_queries(now).is_empty());
    }
    assert_eq!(observe(&session, &queries), row["beforeRestart"]);
    now += ms(1);
    assert!(session.start_completion(now));
    let restart_delays = delays(&session, now);
    if scheduled {
        let due = session.deadline().unwrap();
        assert!(session.take_queries(due - ms(1)).is_empty());
        now = due;
    } else {
        now += typing_delay + ms(2);
    }
    queries.extend(session.take_queries(now));
    let mut restarted = observe(&session, &queries);
    restarted["delays"] = restart_delays;
    assert_eq!(restarted, row["afterRestart"]);

    if scheduled {
        assert!(session.finish_query(&late, None, now).unwrap());
    } else {
        assert!(session.finish_query(&primary, None, now).unwrap());
        assert_eq!(session.deadline(), Some(now + sync));
        now += sync;
        assert!(session.take_queries(now).is_empty());
        now += typing_delay + ms(2);
        assert!(session.take_queries(now).is_empty());
        let mut after_empty = observe(&session, &queries);
        after_empty["delays"] = delays(&session, now);
        assert_eq!(after_empty, row["afterEmpty"]);

        let superseded = if both_empty { None } else { result("fox") };
        assert!(session.finish_query(&late, superseded, now).unwrap());
        queries.extend(session.take_queries(now));
        let mut after_superseded = observe(&session, &queries);
        after_superseded["delays"] = delays(&session, now);
        assert_eq!(after_superseded, row["afterSuperseded"]);
    }
    if both_empty {
        assert!(session.take_queries(now + typing_delay + ms(2)).is_empty());
    } else {
        assert!(
            session
                .finish_query(queries.last().unwrap(), result("follow"), now)
                .unwrap()
        );
        let mut after_publish = observe(&session, &queries);
        after_publish["delays"] = delays(&session, now);
        assert_eq!(after_publish, row["afterPublish"]);
        let due = session.deadline().unwrap();
        assert!(session.take_queries(due - ms(1)).is_empty());
        let [woken] = session.take_queries(due).try_into().unwrap();
        assert!(session.finish_query(&woken, None, due).unwrap());
        queries.push(woken);
    }
    assert_eq!(session.deadline(), None);
    assert_eq!(observe(&session, &queries), row["final"]);
}

#[test]
fn empty_late_reply_waits_for_a_new_update_without_losing_explicit_activation() {
    for line in include_str!("fixtures/autocomplete_late_empty.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let mut state = EditorState::new("前 a");
        let end = state.text().len();
        state
            .update(Transaction::default().with_selection(EditorSelection::single(end, end)))
            .unwrap();
        let mut view = EditorView::new(state);
        let typing_delay = ms(row["typingDelay"].as_u64().unwrap());
        let config = CompletionConfig {
            activate_on_typing: row["activateOnTyping"].as_bool().unwrap(),
            typing_delay,
            ..CompletionConfig::default()
        };
        let mut session = CompletionSession::new(view.state(), config, [A]);
        assert!(session.start_completion(ms(0)));
        let first = session.take_queries(ms(50)).pop().unwrap();
        let mut calls = vec![snapshot(&first)];
        if row["edited"].as_bool().unwrap() {
            type_text(&mut view, &mut session, "b", ms(51));
        }
        assert!(session.finish_query(&first, None, ms(52)).unwrap());
        assert_eq!(json!(read(&session)[..2]), row["afterReply"], "{name}");
        assert_eq!(session.deadline(), None, "{name}");
        let timeout = ms(52) + 2 * typing_delay;
        assert!(session.take_queries(timeout).is_empty(), "{name}");
        assert_eq!(
            json!({"calls": calls, "status": read(&session)[..2]}),
            row["withoutUpdate"],
            "{name}"
        );
        if !row["afterNext"].is_null() {
            type_text(&mut view, &mut session, "c", timeout);
            assert_eq!(session.deadline(), Some(timeout + typing_delay));
            assert!(
                session
                    .take_queries(timeout + typing_delay - ms(1))
                    .is_empty()
            );
            let now = timeout + typing_delay;
            let next = session.take_queries(now).pop().unwrap();
            calls.push(snapshot(&next));
            session
                .finish_query(
                    &next,
                    Some(SourceResult::new(4, vec![CompletionItem::new("abcdef")])),
                    now,
                )
                .unwrap();
            assert_eq!(json!(read(&session)[..2]), row["afterNext"]);
        }
        assert_eq!(json!(calls), row["calls"], "{name}");
    }
}

// Replay the SHA-512-pinned browser capture from fixtures/autocomplete_late_retry.mjs.
#[test]
fn invalid_late_results_retry_with_the_original_explicit_flag() {
    check_late_retry("explicit_map");
    check_late_retry("implicit_invalid");
}

#[test]
fn retrying_an_invalid_late_result_keeps_other_providers_debounced() {
    check_late_retry("independent_sources");
}

fn check_late_retry(name: &str) {
    let expected = include_str!("fixtures/autocomplete_late_retry.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let implicit = name == "implicit_invalid";
    let multiple = name == "independent_sources";
    let typing_delay = ms(expected["typingDelay"].as_u64().unwrap());
    let sync = ms(expected["updateSyncTime"].as_u64().unwrap());
    let mut state = EditorState::new(if implicit { "é " } else { "é f" });
    let end = state.text().len();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(end, end)))
        .unwrap();
    let mut view = EditorView::new(state);
    let config = CompletionConfig {
        typing_delay,
        update_sync_time: sync,
        ..CompletionConfig::default()
    };
    let sources: &[_] = if multiple { &[A, B] } else { &[B] };
    let mut session = CompletionSession::new(view.state(), config, sources.iter().copied());

    let start = if implicit {
        type_text(&mut view, &mut session, "f", ms(0));
        typing_delay
    } else {
        assert!(session.start_completion(ms(0)));
        ms(50)
    };
    let observe = |q: &CompletionQuery| {
        json!([
            if q.source() == A { "primary" } else { "late" },
            q.state().text().as_str(),
            q.position,
            q.explicit,
        ])
    };
    let mut queries = session.take_queries(start);
    let mut calls = queries.iter().map(observe).collect::<Vec<_>>();
    let stale = queries.pop().unwrap();
    let result = |label| SourceResult::new(3, vec![CompletionItem::new(label)]);
    if multiple {
        session
            .finish_query(&queries.pop().unwrap(), Some(result("fox")), start)
            .unwrap();
        assert!(session.take_queries(start + sync).is_empty());
    }
    let status = |session: &CompletionSession| json!(read(session)[..2]);
    assert_eq!(status(&session), expected["initial"]);

    let typed = start + sync + ms(1);
    type_text(&mut view, &mut session, "o", typed);
    let typing_delays = session
        .deadline()
        .map(|due| (due - typed).as_millis())
        .into_iter()
        .collect::<Vec<_>>();
    assert_eq!(json!(typing_delays), expected["typingDelays"]);
    let rejected = if implicit {
        result("foo").with_valid_for_regex("^f$").unwrap()
    } else {
        result("foo").with_map(|_, _| None)
    };
    let reply = typed + ms(1);
    assert!(session.finish_query(&stale, Some(rejected), reply).unwrap());
    assert_eq!(session.deadline(), Some(reply));
    assert!(session.take_queries(reply - ms(1)).is_empty());
    let retries = session.take_queries(reply);
    calls.extend(retries.iter().map(observe));
    assert_eq!(
        json!({"calls": calls, "status": status(&session)}),
        expected["afterReply"],
        "{name}"
    );
    let [retry] = retries.try_into().unwrap();
    let finished_at = if multiple {
        // The reply refreshes the disabled list. The publication debounce
        // replay covers this timing separately from the immediate retry.
        let due = reply + typing_delay;
        assert_eq!(session.deadline(), Some(due));
        assert!(session.take_queries(due - ms(1)).is_empty());
        let [primary] = session.take_queries(due).try_into().unwrap();
        calls.push(observe(&primary));
        session
            .finish_query(&primary, Some(result("follow")), due)
            .unwrap();
        due
    } else {
        assert_eq!(session.deadline(), None);
        reply
    };
    assert_eq!(json!(calls), expected["calls"]);
    assert!(
        session
            .finish_query(&retry, Some(result("foo")), finished_at)
            .unwrap()
    );
    assert_eq!(status(&session), expected["final"]);
    assert_eq!(session.deadline(), None);
}

// Recapture with capture_browser_fixture.mjs <archives> <chrome> @codemirror/autocomplete
// and fixtures/autocomplete_disabled_popup.mjs. Uses autocomplete 6.20.4, state 6.7.6, view 6.44.0.
#[test]
fn disabled_popup_blocks_keyboard_and_commit() {
    check_disabled_popup("commands");
}

#[test]
fn disabled_popup_pointer_picks_require_a_live_source() {
    for name in ["surviving_pointer", "updated_pointer", "pending_pointer"] {
        check_disabled_popup(name);
    }
}

#[test]
fn disabled_popup_rebuilds_on_reply_or_sync() {
    for name in ["reply", "sync", "empty"] {
        check_disabled_popup(name);
    }
}

fn check_disabled_popup(name: &str) {
    let expected = include_str!("fixtures/autocomplete_disabled_popup.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let duration = |key: &str| ms(expected[key].as_u64().unwrap());
    let config = CompletionConfig {
        typing_delay: duration("typingDelay"),
        update_sync_time: duration("updateSyncTime"),
        interaction_delay: duration("interactionDelay"),
        ..CompletionConfig::default()
    };
    let mut state = EditorState::new("é f!");
    state
        .update(Transaction::default().with_selection(EditorSelection::single(4, 4)))
        .unwrap();
    let mut view = EditorView::new(state);
    let sources: &[_] = if name == "empty" { &[A] } else { &[A, B] };
    let mut session = CompletionSession::new(view.state(), config, sources.iter().copied());
    let observe = |q: &CompletionQuery| {
        let mut call = vec![json!(if q.source() == A { "stable" } else { "refresh" })];
        call.extend(snapshot(q).as_array().unwrap().iter().cloned());
        json!(call)
    };
    assert!(session.start_completion(ms(0)));
    let start = ms(50);
    let queries = session.take_queries(start);
    let mut calls = queries.iter().map(observe).collect::<Vec<_>>();
    let mut format = CompletionItem::new("format");
    format.commit_characters = Some(vec!['.']);
    let initial = SourceResult::new(3, [format, CompletionItem::new("follow")]);
    let initial = if name == "updated_pointer" {
        initial.with_update(|_, range, _| {
            let mut result = SourceResult::new(4, [CompletionItem::new("other")]);
            result.to = Some(range.end);
            result.filter = false;
            Some(result)
        })
    } else {
        initial
            .with_valid_for_regex(if name == "empty" { "f" } else { "fo?" })
            .unwrap()
    };
    session
        .finish_query(&queries[0], Some(initial), start)
        .unwrap();
    if let Some(query) = queries.get(1) {
        let result = SourceResult::new(3, [CompletionItem::new("fox")]);
        session.finish_query(query, Some(result), start).unwrap();
    }
    let now = start + config.interaction_delay;
    let ready = session
        .move_selection(true, CompletionStep::Option, now)
        .unwrap();
    assert_eq!(json!(ready), expected["ready"], "{name}");
    assert_eq!(json!(read(&session)), expected["initial"], "{name}");
    let old_ids = session.options().unwrap();
    let target = if name == "pending_pointer" {
        "fox"
    } else {
        "format"
    };
    let id = old_ids.iter().find(|o| o.item.label == target).unwrap().id;
    let fox = old_ids.iter().find(|o| o.item.label == "fox").map(|o| o.id);
    // The browser retains the old DOM rows, while public queries hide them.
    assert_eq!(expected["disabled"][1], json!([true, labels(&session)]));
    type_text(&mut view, &mut session, "o", now);
    let disabled = read(&session);
    let mut picked_at = now;
    let edit = match name {
        "commands" => {
            let accept = session.accept_selected(now).unwrap().is_some();
            let moved = session
                .move_selection(true, CompletionStep::Option, now)
                .unwrap();
            assert_eq!(json!([accept, moved]), expected["action"], "{name}");
            assert!(session.accept(id, now).unwrap().is_none());
            assert!(session.commit(id, '.').unwrap().is_none());
            None
        }
        name if name.ends_with("_pointer") => {
            assert_eq!(expected["action"], true, "browser consumed the click");
            let edit = session
                .accept_pointer_with(id, |state, option| {
                    Ok(
                        insert_completion_text(state, option.range, &option.item.label)?
                            .with_annotation(picked_completion().of(option.item.clone())),
                    )
                })
                .unwrap();
            assert_eq!(edit.is_some(), name != "pending_pointer", "{name}");
            edit
        }
        "reply" | "sync" | "empty" => {
            let due = now + config.typing_delay;
            assert_eq!(session.deadline(), Some(due), "{name}");
            assert!(session.take_queries(due - ms(1)).is_empty());
            let [query] = session.take_queries(due).try_into().unwrap();
            calls.push(observe(&query));
            if name == "empty" {
                session.finish_query(&query, None, due).unwrap();
                assert_eq!(session.deadline(), None);
                assert!(
                    session
                        .accept_pointer_with(id, |_, _| Ok(()))
                        .unwrap()
                        .is_none()
                );
                None
            } else {
                if name == "reply" {
                    let result = SourceResult::new(3, [CompletionItem::new("foobar")]);
                    session.finish_query(&query, Some(result), due).unwrap();
                    assert_eq!(session.deadline(), None);
                    assert!(
                        session
                            .accept_pointer_with(fox.unwrap(), |_, _| Ok(()))
                            .unwrap()
                            .is_none(),
                        "the old row is not displayed even though its source now has a result"
                    );
                    picked_at = due;
                } else {
                    picked_at = due + config.update_sync_time;
                    assert_eq!(session.deadline(), Some(picked_at));
                    assert!(session.take_queries(picked_at - ms(1)).is_empty());
                    assert_eq!(read(&session), disabled);
                    assert!(session.take_queries(picked_at).is_empty());
                    assert!(!query.is_cancelled());
                }
                assert_eq!(json!(read(&session)), expected["action"][0], "{name}");
                let edit = session.accept_selected(picked_at).unwrap();
                assert_eq!(json!(edit.is_some()), expected["action"][2], "{name}");
                edit
            }
        }
        _ => unreachable!(),
    };
    assert_eq!(json!(disabled), expected["disabled"][0], "{name}");
    if let Some(edit) = &edit {
        apply(&mut view, &mut session, edit, picked_at).unwrap();
    }
    let picks: Vec<_> = edit
        .as_ref()
        .and_then(|edit| edit.annotation(picked_completion()))
        .map(|pick| &pick.label)
        .into_iter()
        .collect();
    assert_eq!(json!(picks), expected["picks"], "{name}");
    assert_eq!(json!(calls), expected["calls"], "{name}");
    assert_eq!(
        json!(view.state().text().as_str()),
        expected["doc"],
        "{name}"
    );
    assert_eq!(json!(read(&session)), expected["final"], "{name}");
}

fn pick() -> CompletionItem {
    let mut item = CompletionItem::new("foo");
    item.insert = Some("foo.".into());
    item.commit_characters = Some(vec![';']);
    item
}

fn stamp(transaction: &Transaction) -> Value {
    json!([
        transaction.annotation(picked_completion()).unwrap().label,
        transaction.user_event().unwrap(),
    ])
}

#[test]
fn accepted_completion_resets_all_sources_without_reusing_results() {
    let expected = row("chain");
    assert_eq!(expected["reused"], json!([]));
    let mut view = mount(Extension::default());
    let mut session = session(&view, [A, B])
        .with_activate_on_completion(|item| item.insert.as_deref() == Some("foo."));
    let [first, slow] = session.take_queries(ms(50)).try_into().unwrap();
    let result = SourceResult::new(3, vec![pick()])
        .with_valid_for(|_, _, _| panic!("reactivation must not call validFor"))
        .with_map(|_, _| panic!("reactivation must not map the result"))
        .with_update(|_, _, _| panic!("reactivation must not update the result"));
    session.finish_query(&first, Some(result), ms(50)).unwrap();
    assert_eq!(session.deadline(), Some(ms(60)));
    assert!(session.take_queries(ms(60)).is_empty());
    let id = session.selected().unwrap();
    let early = session.accept_selected(ms(134)).unwrap().is_some();
    let tx = session.accept_selected(ms(135)).unwrap();
    assert_eq!(json!(tx.is_some()), expected["accepted"]);
    let tx = tx.unwrap();
    apply(&mut view, &mut session, &tx, ms(135)).unwrap();
    assert_eq!(json!(early), expected["early"]);
    assert_eq!(json!(read(&session)), expected["pending"]);
    assert_eq!(json!(slow.is_cancelled()), expected["aborted"]);
    assert_eq!(
        json!(session.accept(id, ms(135)).unwrap().is_some()),
        expected["acceptedWhilePending"]
    );
    assert!(session.take_queries(ms(159)).is_empty());
    assert_eq!(session.deadline(), Some(ms(160)));
    let [next, other] = session.take_queries(ms(160)).try_into().unwrap();
    assert_eq!([next.source(), other.source()], [A, B]);
    assert_eq!(
        json!([snapshot(&first), snapshot(&next)]),
        expected["primary"]
    );
    assert_eq!(
        json!([snapshot(&slow), snapshot(&other)]),
        expected["secondary"]
    );
    let late = SourceResult::new(3, vec![CompletionItem::new("foo late")]);
    assert!(!session.finish_query(&slow, Some(late), ms(160)).unwrap());
    let result = SourceResult::new(next.position, vec![CompletionItem::new("bar")]);
    session.finish_query(&next, Some(result), ms(160)).unwrap();
    session.finish_query(&other, None, ms(160)).unwrap();
    assert_eq!(json!(read(&session)), expected["ready"]);
    assert!(session.accept(id, ms(160)).unwrap().is_none());
    let follow = session.accept_selected(ms(160)).unwrap();
    assert_eq!(json!(follow.is_some()), expected["nextAccepted"]);
    let follow = follow.unwrap();
    assert_eq!(json!([stamp(&tx), stamp(&follow)]), expected["picks"]);
    apply(&mut view, &mut session, &follow, ms(160)).unwrap();
    let [status, labels, selected] = read(&session);
    assert_eq!(
        json!([view.state().text().as_str(), status, labels, selected]),
        expected["final"]
    );
    assert!(session.deadline().is_none());
}

#[test]
fn pick_annotations_and_input_gates_match_the_browser() {
    for mode in [
        "event_only",
        "annotation_only",
        "subtype",
        "snippet",
        "commit",
        "pointer",
        "no_dispatch",
        "read_only",
    ] {
        let expected = row(mode);
        let mut view = mount(READ_ONLY.of(mode == "read_only"));
        let mut session = session(&view, [A]).with_activate_on_completion(|_| true);
        let first = session.take_queries(ms(50)).pop().unwrap();
        session
            .finish_query(&first, Some(SourceResult::new(3, vec![pick()])), ms(50))
            .unwrap();
        let id = session.selected().unwrap();
        let tx = match mode {
            "event_only" | "annotation_only" | "subtype" => {
                let changes = ChangeSet::single(Change::new(6..6, ".")).unwrap();
                let tx = Transaction::new(changes)
                    .with_selection(EditorSelection::single(7, 7))
                    .with_user_event(if mode == "annotation_only" {
                        "input.custom"
                    } else {
                        "input.complete.subtype"
                    });
                Some(if mode == "event_only" {
                    tx
                } else {
                    tx.with_annotation(picked_completion().of(pick()))
                })
            }
            "snippet" => session
                .accept_with(id, ms(125), |state, option| {
                    let (mut tx, snippet) =
                        Snippet::parse("${field}").insert(state, option.range, "  ")?;
                    if let Some(snippet) = snippet {
                        tx = tx.with_effects([start_snippet(snippet)]);
                    }
                    Ok(tx
                        .with_user_event("input.complete")
                        .with_annotation(picked_completion().of(option.item.clone())))
                })
                .unwrap(),
            "commit" => session.commit(id, ';').unwrap(),
            "pointer" => {
                assert_eq!(
                    json!(session.accept(id, ms(50)).unwrap().is_some()),
                    expected["early"]
                );
                session
                    .accept_pointer_with(id, |state, option| {
                        let tx = insert_completion_text(
                            state,
                            option.range,
                            option.item.insert.as_deref().unwrap(),
                        )?;
                        Ok(tx.with_annotation(picked_completion().of(option.item.clone())))
                    })
                    .unwrap()
            }
            "no_dispatch" | "read_only" => session.accept_selected(ms(125)).unwrap(),
            _ => unreachable!(),
        };
        assert_eq!(tx.is_none(), mode == "read_only");
        let now = if matches!(mode, "commit" | "pointer") {
            ms(50)
        } else {
            ms(125)
        };
        if mode != "no_dispatch"
            && let Some(tx) = tx
        {
            apply(&mut view, &mut session, &tx, now).unwrap();
        }
        let pending = session.status() == CompletionStatus::Pending;
        assert_eq!(json!(pending), expected["pending"], "{mode}");
        assert!(session.take_queries(now + ms(24)).is_empty(), "{mode}");
        let mut calls = vec![snapshot(&first)];
        for next in session.take_queries(now + ms(25)) {
            calls.push(snapshot(&next));
            session.finish_query(&next, None, now + ms(25)).unwrap();
        }
        assert_eq!(json!(calls), expected["calls"], "{mode}");
        assert_eq!(view.state().text().as_str(), expected["doc"], "{mode}");
    }
}

#[test]
fn filtered_and_failed_completion_application_does_not_activate() {
    let replace = transaction_filter(|_, tx| {
        let Some(item) = tx.annotation(picked_completion()) else {
            return Ok(tx);
        };
        Ok(
            Transaction::new(ChangeSet::single(Change::new(3..6, "foo!"))?)
                .with_selection(tx.selection().unwrap().clone())
                .with_effects(tx.effects().iter().cloned())
                .with_user_event("input.complete")
                .with_annotation(picked_completion().of(item.clone())),
        )
    });
    let remove_effect = transaction_filter(|_, tx| {
        let Some(item) = tx.annotation(picked_completion()) else {
            return Ok(tx);
        };
        Ok(Transaction::new(tx.changes().clone())
            .with_selection(tx.selection().unwrap().clone())
            .with_user_event("input.complete")
            .with_annotation(picked_completion().of(item.clone())))
    });
    let reject = change_filter(|_, tx| {
        if tx.is_user_event("input.complete") {
            ChangePermission::Reject
        } else {
            ChangePermission::Allow
        }
    });
    let fail = transaction_filter(|_, tx| {
        if tx.is_user_event("input.complete") {
            Err(EditError::InvalidRange)
        } else {
            Ok(tx)
        }
    });
    for (extension, expected_doc, expected_result) in [
        (replace, "é foo!", Ok(())),
        (remove_effect, "é foo.", Ok(())),
        (reject, "é foo", Ok(())),
        (fail, "é foo", Err(EditError::InvalidRange)),
    ] {
        let mut view = mount(extension);
        let mut session =
            session(&view, [A]).with_activate_on_completion(|_| panic!("pick was not accepted"));
        let first = session.take_queries(ms(50)).pop().unwrap();
        session
            .finish_query(&first, Some(SourceResult::new(3, vec![pick()])), ms(50))
            .unwrap();
        let tx = session
            .accept_selected(ms(125))
            .unwrap()
            .unwrap()
            .with_effects([StateEffectType::new().of(())]);
        assert_eq!(
            apply(&mut view, &mut session, &tx, ms(125)),
            expected_result
        );
        assert_eq!(view.state().text().as_str(), expected_doc);
        assert!(session.deadline().is_none());
    }
}

#[test]
fn host_comparison_breaks_only_final_score_ties_before_adjacent_deduplication() {
    let compare = |a: &CompletionItem, b: &CompletionItem| b.sort_text.cmp(&a.sort_text);
    let configured = EditorState::with_extensions("", compare_completion_ties(compare)).unwrap();
    let default = EditorState::new("");
    for session in [
        CompletionSession::new(&default, CompletionConfig::default(), [A, B, C])
            .with_compare_completions(compare),
        CompletionSession::new(&configured, CompletionConfig::default(), [A, B, C]),
    ] {
        check_tie_order(session);
    }
}

fn check_tie_order(mut session: CompletionSession) {
    session.start(true, ms(0));
    let [first, second, third] = session.take_queries(ms(50)).try_into().unwrap();
    let item = |label, key: &str, display: Option<&str>| {
        let mut item = CompletionItem::new(label);
        item.sort_text = Some(key.into());
        item.display_label = display.map(str::to_owned);
        item
    };
    let mut boosted = item("boosted", "a", None);
    boosted.boost = 5;
    let mut fixed = item("fixed", "z", None);
    fixed.section = Some(("Section".into(), SectionRank::Fixed(1)));
    let mut last_same = item("same", "a", Some("last same"));
    last_same.info = Some("separate".into());
    let mut rich_value = item("value", "z", Some("rich value"));
    rich_value.info = Some("preferred".into());
    let mut unfiltered =
        SourceResult::new(0, vec![item("pin1", "a", None), item("pin2", "z", None)]);
    unfiltered.filter = false;
    let first_result = SourceResult::new(
        0,
        vec![
            item("same", "z", Some("first same")),
            item("alpha", "m", None),
            boosted,
            fixed,
        ],
    );
    let second_result = SourceResult::new(
        0,
        vec![
            last_same,
            item("value", "z", Some("plain value")),
            rich_value,
            item("beta", "m", None),
        ],
    )
    .with_match_ranges(|option, matches| {
        assert!(matches.is_some());
        if option.display_label.as_deref() == Some("rich value") {
            std::iter::once(0..4).collect()
        } else {
            Vec::new()
        }
    });
    for (query, result) in [
        (&first, first_result),
        (&second, second_result),
        (&third, unfiltered),
    ] {
        session.finish_query(query, Some(result), ms(60)).unwrap();
    }
    assert_eq!(json!(labels(&session)), row("compare")["labels"]);
    let rows = session.options().unwrap();
    assert_eq!(rows[4].id.source(), B);
    assert_eq!(
        rows[4].match_ranges,
        std::iter::once(0..4).collect::<Vec<_>>()
    );
    assert_eq!(
        session.selected_completion().unwrap().unwrap().item.label,
        "pin1"
    );
}
