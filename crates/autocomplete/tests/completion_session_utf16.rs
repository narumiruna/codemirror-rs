//! Replay the ready-result slice of Autocomplete 6.20.4 on State 6.7.6.

use std::{cmp::Ordering, fmt::Write, ops::Range, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionResult, CompletionSession, MatchMode, PickedCompletion,
    ReadyCompletionResult, picked_completion, rank_completions_in_state_by,
};
use codemirror_state::{
    EditError,
    utf16::{EditorSelection, EditorState, StateConfig, Text, TextInput},
};

const HI: u16 = 0xd83d;
const LO: u16 = 0xde00;
const LF: u16 = 0x0a;
const SEPARATOR: &[u16] = &[0xd800, 0x7c];
const QUERY: &[u16] = &[LO, 0xd800, 0x7c, 0xdc00];
const INSERT: &[u16] = &[0x49, 0xd800, 0x7c, 0x4a, LF, 0xd801];

fn state(read_only: bool) -> EditorState {
    let doc = Text::from_lines(&[&[LF, HI, LO], &[0xdc00], &[0x7a]]).unwrap();
    EditorState::new_with_config(
        TextInput::Text(&doc),
        EditorSelection::single(5, 5),
        StateConfig::new(&[], false)
            .with_read_only(read_only)
            .with_line_separator(SEPARATOR),
    )
    .unwrap()
}

fn owned(item: Completion<'_>) -> Arc<PickedCompletion> {
    Arc::new((&item).into())
}

fn source(range: Range<usize>, options: &[Arc<PickedCompletion>]) -> ReadyCompletionResult<'_> {
    ReadyCompletionResult {
        range,
        options,
        filter: true,
        commit_characters: &[],
    }
}

fn publish(
    session: &mut CompletionSession,
    state: &EditorState,
    results: &[ReadyCompletionResult<'_>],
) {
    session
        .publish(state, results, MatchMode::Strict, |_, _| Ordering::Equal)
        .unwrap();
}

fn units(text: &[u16]) -> String {
    text.iter()
        .map(|unit| format!("{unit:x}"))
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn replay_pinned_ready_session() {
    let mut expected = include_str!("fixtures/completion_session_utf16.tsv")
        .lines()
        .filter(|line| !line.starts_with('#'));
    let mut check = |line: String| assert_eq!(line, expected.next().unwrap());
    let start = state(false);
    let exact = Completion {
        insert: Some(INSERT),
        ..Completion::new(QUERY)
    };
    let raw = [owned(Completion::new(&[LF, HI]))];
    let prefix = owned(Completion {
        display_label: Some(&[0x61]),
        ..Completion::new(&[LO, 0xd800, 0x7c, 0xdc00, 0x21])
    });
    let flat = owned(Completion::new(&[LO, LF, 0xdc00]));
    let options = [owned(exact), prefix, flat];
    let refreshed = [
        owned(Completion {
            boost: Some(1),
            ..exact
        }),
        options[0].clone(),
        options[1].clone(),
        options[2].clone(),
    ];
    let active = [source(2..5, &options), source(0..2, &raw)];
    let refresh = [source(2..5, &refreshed), source(0..2, &raw)];
    let mut session = CompletionSession::new(true);
    check(format!(
        "queries\t{}\t{}",
        units(&start.slice_doc(2..5).unwrap()),
        units(&start.slice_doc(0..2).unwrap())
    ));
    for (name, results, step) in [
        ("open", Some(&active), None),
        ("refresh-default", Some(&refresh), None),
        ("next", Some(&active), Some(true)),
        ("refresh-keep", Some(&refresh), None),
        ("refresh-return", Some(&active), None),
        ("previous", None, Some(false)),
        ("previous-wrap", None, Some(false)),
        ("next-wrap", None, Some(true)),
    ] {
        if let Some(results) = results {
            publish(&mut session, &start, results);
        }
        if let Some(forward) = step {
            assert!(session.move_selection(forward));
        }
        check(show(name, &session));
    }
    let pick = session.accept_selected(&start).unwrap().unwrap();
    assert!(pick.start().same_snapshot(&start));
    let plan = pick.plan();
    assert!(plan.is_user_event("input.complete"));
    let picked = plan.annotation(picked_completion()).unwrap();
    let annotation = format!(
        "{}\t{}\tinput.complete\t{}",
        units(&picked.label),
        units(picked.insert.as_deref().unwrap()),
        u8::from(plan.scroll_into_view)
    );
    let applied = pick.apply().unwrap().state;
    let doc = applied
        .text()
        .to_lines()
        .iter()
        .map(|line| units(line))
        .collect::<Vec<_>>()
        .join(";");
    check(format!(
        "pick\t{doc}\t{}\t{annotation}",
        applied.selection().main().head()
    ));
    assert!(session.accept_selected(&applied).unwrap().is_none());

    let mut session = CompletionSession::new(false);
    publish(&mut session, &start, &active);
    check(show("unselected", &session));
    check(format!(
        "unselected-pick\t{}",
        u8::from(session.accept_selected(&start).unwrap().is_some())
    ));
    assert!(session.move_selection(false));
    check(show("unselected-previous", &session));
    check(format!(
        "close\t{}\t{}\t{}\t{}",
        u8::from(session.close()),
        u8::from(session.close()),
        u8::from(session.move_selection(true)),
        u8::from(session.accept_selected(&start).unwrap().is_some())
    ));
    let read_only = state(true);
    publish(&mut session, &read_only, &active);
    assert!(session.move_selection(true));
    assert_eq!(session.selected_index(), Some(0));
    check(format!(
        "read-only\t{}",
        u8::from(session.accept_selected(&read_only).unwrap().is_some())
    ));
    assert!(expected.next().is_none());
}

fn show(name: &str, session: &CompletionSession) -> String {
    let selected = session
        .selected_index()
        .map_or("-1".to_owned(), |index| index.to_string());
    let mut line = format!("{name}\t{selected}");
    for row in session.rows() {
        let matches = row
            .match_ranges
            .iter()
            .flat_map(|range| [range.start, range.end])
            .map(|at| at.to_string())
            .collect::<Vec<_>>()
            .join(",");
        write!(
            line,
            "\t{}/{}:{}/{}/{}",
            units(&row.item.label),
            row.range.start,
            row.range.end,
            row.score,
            if matches.is_empty() { "-" } else { &matches }
        )
        .unwrap();
    }
    line
}

#[test]
fn row_handles_are_owned_and_bound_to_publication_and_snapshot() {
    let mut session = CompletionSession::new(true);
    let start = state(false);
    let row = {
        let items = [owned(Completion::new(QUERY))];
        publish(&mut session, &start, &[source(2..5, &items)]);
        session.rows()[0].clone()
    };
    assert_eq!(row.item.label, QUERY);
    assert!(session.accept(&start.clone(), &row).unwrap().is_some());
    assert!(session.accept(&state(false), &row).unwrap().is_none());
    let items = [row.item.clone()];
    publish(&mut session, &start, &[source(2..5, &items)]);
    assert!(session.accept(&start, &row).unwrap().is_none());
    let row = session.rows()[0].clone();
    let mut other = CompletionSession::new(true);
    let unfiltered = ReadyCompletionResult {
        filter: false,
        ..source(2..5, &items)
    };
    publish(&mut other, &start, &[unfiltered]);
    assert!(other.rows()[0].match_ranges.is_empty());
    assert!(other.accept(&start, &other.rows()[0]).unwrap().is_some());
    assert!(other.accept(&start, &row).unwrap().is_none());
    assert!(session.close());
    assert!(session.accept(&start, &row).unwrap().is_none());
}

#[test]
fn rebuilt_lists_use_item_identity_and_fail_closed() {
    let mut session = CompletionSession::new(true);
    let start = state(false);
    let items = [
        owned(Completion::new(QUERY)),
        owned(Completion::new(&[LO, 0xd800, 0x7c, 0xdc00, 0x21])),
    ];
    publish(&mut session, &start, &[source(2..5, &items)]);
    assert!(session.move_selection(true));
    let fresh = [items[0].clone(), Arc::new((*items[1]).clone())];
    publish(&mut session, &start, &[source(2..5, &fresh)]);
    assert_eq!(session.selected_index(), Some(0));
    let row = session.rows()[0].clone();
    let bad = ReadyCompletionResult {
        filter: false,
        ..source(2..99, &items)
    };
    assert_eq!(
        session.publish(&start, &[bad], MatchMode::Strict, |_, _| Ordering::Equal),
        Err(EditError::InvalidRange)
    );
    assert!(session.rows().is_empty());
    assert!(session.accept(&start, &row).unwrap().is_none());
    publish(&mut session, &start, &[source(2..5, &items)]);
    publish(&mut session, &start, &[source(0..2, &items)]);
    assert!(session.rows().is_empty());
    assert_eq!(session.selected_index(), None);
}

#[test]
fn state_ranking_checks_filtered_ranges_only() {
    let start = state(false);
    let items = [Completion::new(QUERY)];
    let mut source = CompletionResult {
        range: 2..5,
        options: &items,
        filter: true,
    };
    let rank = |source| {
        rank_completions_in_state_by(&start, &[source], MatchMode::Strict, |_, _| Ordering::Equal)
    };
    let rows = rank(source.clone()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].match_ranges.as_slice(),
        std::slice::from_ref(&(0..4))
    );
    assert_eq!(rows[0].range, 2..5);
    source.range = 5..8;
    assert_eq!(rank(source.clone()), Err(EditError::InvalidRange));
    source.filter = false;
    assert_eq!(rank(source).unwrap()[0].range, 5..8);
}
