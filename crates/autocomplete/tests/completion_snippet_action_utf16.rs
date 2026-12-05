//! Replay actual ready-list acceptance in Autocomplete 6.20.4.

use std::{
    cmp::Ordering,
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_autocomplete::{
    Snippet,
    autocomplete::utf16::{
        Completion, CompletionAction, CompletionRow, CompletionSession, MatchMode,
        PickedCompletion, ReadyCompletionResult, picked_completion,
    },
    snippet::utf16::{active_snippet, next_snippet_field},
};
use codemirror_state::{
    EditError, Transaction,
    utf16::{
        CandidateFilterResult, ChangePermission, EditorSelection, EditorState, PreparedTransaction,
        SelectionRange, StateConfig, Text, TextInput, TransactionExtension,
    },
};

const EVENT: &str = "input.complete";
const TIME: u64 = 4242;
const TEMPLATE: &str = "${2:🦀}\r\n\t${1:名} / #{1:é}${0}";

fn options() -> [Arc<PickedCompletion>; 2] {
    let plain = Completion {
        insert: Some(&[116, 101, 120, 116, 0xdfff]),
        ..Completion::new(&[0xde00, 103, 101, 116])
    };
    let snippet = Completion {
        detail: Some(&[0xd801]),
        kind: Some(&[107, 101, 121, 119, 111, 114, 100]),
        ..Completion::new(&[0xde00, 103, 111])
    };
    [Arc::new((&plain).into()), Arc::new((&snippet).into())]
}

fn start(config: StateConfig) -> EditorState {
    let text = Text::from_lines(&[
        &[32, 32, 0xd83d, 0xde00, 103, 84, 65, 73, 76, 0xd800],
        &[120, 0xdfff],
    ])
    .unwrap();
    EditorState::new_with_config(
        TextInput::Text(&text),
        EditorSelection::new(
            vec![SelectionRange::new(9, 5), SelectionRange::new(12, 12)],
            0,
        )
        .unwrap(),
        config.with_line_separator(&[124, 124]),
    )
    .unwrap()
}

fn publish(
    session: &mut CompletionSession,
    state: &EditorState,
    options: &[Arc<PickedCompletion>],
    range: Range<usize>,
) {
    session
        .publish(
            state,
            &[ReadyCompletionResult {
                range,
                options,
                filter: true,
                commit_characters: &[],
            }],
            MatchMode::Strict,
            |_, _| Ordering::Equal,
        )
        .unwrap();
}

fn snippet_action() -> CompletionAction {
    CompletionAction::Snippet {
        snippet: Snippet::parse(TEMPLATE),
        indent_unit: vec![9],
    }
}

#[test]
fn replay_pinned_ready_list_snippet_actions() {
    for fixture in include_str!("fixtures/completion_snippet_action_utf16.tsv").lines() {
        let columns = fixture.split('\t').collect::<Vec<_>>();
        let [name, rows, expected_trace, expected, states @ ..] = columns.as_slice() else {
            panic!("bad fixture: {fixture}");
        };
        let rejected = *name == "change-rejected";
        let trace = Arc::new(Mutex::new(Vec::new()));
        let config = StateConfig::new(&[], true)
            .with_read_only(*name == "read-only")
            .with_candidate_change_filter({
                let trace = trace.clone();
                move |tr| {
                    if tr.plan().is_user_event(EVENT) {
                        trace
                            .lock()
                            .unwrap()
                            .push(format!("change:{}", describe(tr)?));
                        if rejected {
                            return Ok(ChangePermission::Reject);
                        }
                    }
                    Ok(ChangePermission::Allow)
                }
            })
            .with_candidate_filter({
                let trace = trace.clone();
                move |tr| {
                    if tr.plan().is_user_event(EVENT) {
                        trace
                            .lock()
                            .unwrap()
                            .push(format!("filter:{}", describe(tr)?));
                    }
                    Ok(CandidateFilterResult::Keep)
                }
            })
            .with_candidate_extender({
                let trace = trace.clone();
                move |tr| {
                    if tr.plan().is_user_event(EVENT) {
                        trace
                            .lock()
                            .unwrap()
                            .push(format!("extend:{}", describe(tr)?));
                    }
                    Ok(TransactionExtension::default())
                }
            });
        let state = start(config);
        let items = options();
        let mut session = CompletionSession::new(true);
        let from = if *name == "filtered-out" { 2 } else { 3 };
        publish(&mut session, &state, &items, from..5);
        let ranked: String = session
            .rows()
            .iter()
            .map(|row| {
                if Arc::ptr_eq(&row.item, &items[1]) {
                    'S'
                } else {
                    assert!(Arc::ptr_eq(&row.item, &items[0]));
                    'T'
                }
            })
            .collect();
        assert_eq!(
            if ranked.is_empty() { "-" } else { &ranked },
            *rows,
            "{name}"
        );
        if *name != "plain" && !ranked.is_empty() {
            assert!(session.move_selection(true));
        }
        let mut resolved = false;
        let pick = session.selected_index().and_then(|at| {
            let row = &session.rows()[at];
            session
                .accept_with_action(
                    &state,
                    row,
                    &[Transaction::time_annotation().of(TIME)],
                    |current| {
                        assert!(std::ptr::eq(current, row.as_ref()));
                        resolved = true;
                        Ok(if Arc::ptr_eq(&current.item, &items[1]) {
                            snippet_action()
                        } else {
                            CompletionAction::Text
                        })
                    },
                )
                .unwrap()
        });
        let (actual, mut after) = if let Some(pick) = pick {
            assert!(pick.start().same_snapshot(&state));
            assert_eq!(
                pick.plan().annotation(picked_completion()),
                Some(items[usize::from(*name != "plain")].as_ref())
            );
            (describe(&pick).unwrap(), pick.apply().unwrap().state)
        } else {
            ("blocked".to_owned(), state.clone())
        };
        assert_eq!(resolved, *expected != "blocked", "{name}");
        assert_eq!(actual, *expected, "{name}");
        let observed = trace.lock().unwrap().join("#");
        assert_eq!(
            if observed.is_empty() { "-" } else { &observed },
            *expected_trace,
            "{name}"
        );
        assert_eq!(snapshot(&after), states[0], "{name}");
        if *name == "linked" {
            for snapshot_expected in &states[1..] {
                after = next_snippet_field(&after)
                    .unwrap()
                    .unwrap()
                    .apply(&after)
                    .unwrap()
                    .state;
                assert_eq!(snapshot(&after), *snapshot_expected);
            }
            assert!(next_snippet_field(&after).unwrap().is_none());
        }
    }
}

#[test]
fn action_resolver_never_runs_for_stale_or_synthetic_rows() {
    let config = || StateConfig::new(&[], true);
    let state = start(config());
    let same_contents = start(config());
    let items = options();
    let mut session = CompletionSession::new(true);
    publish(&mut session, &state, &items, 3..5);
    let row = session.rows()[1].clone();
    let imitation = CompletionRow {
        item: row.item.clone(),
        range: row.range.clone(),
        score: row.score,
        match_ranges: row.match_ranges.clone(),
        commit_characters: row.commit_characters.clone(),
    };
    let declined = |session: &CompletionSession, state, row| {
        assert!(
            session
                .accept_with_action(state, row, &[], |_| panic!(
                    "ineligible row reached the resolver"
                ))
                .unwrap()
                .is_none()
        );
    };
    // Equal content is not snapshot identity, and the same item is not row identity.
    declined(&session, &same_contents, &row);
    declined(&session, &state, &imitation);
    let applied = session
        .accept_with_action(&state.clone(), &row, &[], |_| Ok(snippet_action()))
        .unwrap()
        .unwrap()
        .apply()
        .unwrap();
    declined(&session, &applied.state, &row);
    publish(&mut session, &state, &items, 3..5);
    assert!(Arc::ptr_eq(&session.rows()[1].item, &row.item));
    declined(&session, &state, &row);
    let row = session.rows()[1].clone();
    publish(&mut session, &state, &items, 2..5);
    assert!(session.rows().is_empty());
    declined(&session, &state, &row);
}

fn describe(tr: &PreparedTransaction<'_>) -> Result<String, EditError> {
    let plan = tr.plan();
    let item = plan.annotation(picked_completion()).unwrap();
    let optional = |data: Option<&[u16]>| data.map_or_else(|| "-".to_owned(), units);
    Ok(format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}",
        units(&item.label),
        optional(item.insert.as_deref()),
        optional(item.detail.as_deref()),
        plan.annotation(Transaction::time_annotation()).unwrap(),
        u8::from(plan.is_user_event(EVENT)),
        u8::from(plan.scroll_into_view),
        plan.effects.len(),
        plan.changes.to_json(),
        selection(&plan.new_selection(tr.start())?),
    ))
}

fn snapshot(state: &EditorState) -> String {
    let doc = state
        .text()
        .to_lines()
        .iter()
        .map(|line| units(line))
        .collect::<Vec<_>>()
        .join(";");
    format!(
        "{doc}|{}|{}",
        selection(state.selection()),
        u8::from(active_snippet(state).unwrap().is_some())
    )
}

fn selection(selection: &EditorSelection) -> String {
    let ranges = selection
        .ranges()
        .iter()
        .map(|r| format!("{},{}", r.anchor(), r.head()))
        .collect::<Vec<_>>()
        .join(";");
    format!("{}:{ranges}", selection.main_index())
}

fn units(text: &[u16]) -> String {
    text.iter()
        .map(|unit| format!("{unit:x}"))
        .collect::<Vec<_>>()
        .join(",")
}
