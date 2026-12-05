//! Replay the pinned fixed-list source on exact UTF-16 state snapshots.

use std::{cmp::Ordering, sync::Arc};

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionSession, ListSource, MatchMode, PickedCompletion, completion_source,
    completion_sources_at,
};
use codemirror_state::{
    EditError, Precedence,
    utf16::{EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};

fn rows(kind: &str) -> impl Iterator<Item = Vec<&'static str>> {
    include_str!("fixtures/completion_list_utf16.tsv")
        .lines()
        .filter_map(move |line| {
            let (tag, data) = line.split_once('\t')?;
            (tag == kind).then(|| data.split('\t').collect())
        })
}

fn units(text: &str) -> Vec<u16> {
    text.split(',')
        .filter(|unit| !unit.is_empty())
        .flat_map(|unit| {
            let (unit, count) = unit.split_once('*').unwrap_or((unit, "1"));
            std::iter::repeat_n(
                u16::from_str_radix(unit, 16).unwrap(),
                count.parse().unwrap(),
            )
        })
        .collect()
}

fn state(mode: &str, doc: &str, separator: &str) -> EditorState {
    let mut config = StateConfig::default();
    if separator != "-" {
        config = config.with_line_separator(&units(separator));
    }
    let caret = EditorSelection::single(0, 0);
    match mode {
        "raw" => EditorState::new_with_config(TextInput::Units(&units(doc)), caret, config),
        "lines" => {
            let lines: Vec<_> = doc.split(';').map(units).collect();
            let lines: Vec<_> = lines.iter().map(Vec::as_slice).collect();
            let doc = Text::from_lines(&lines).unwrap();
            EditorState::new_with_config(TextInput::Text(&doc), caret, config)
        }
        _ => panic!("invalid fixture mode: {mode}"),
    }
    .unwrap()
}

fn source(labels: &str) -> ListSource {
    let options = if labels == "-" {
        Vec::new()
    } else {
        labels
            .split(';')
            .map(|label| Arc::new((&Completion::new(&units(label))).into()))
            .collect::<Vec<_>>()
    };
    ListSource::new(options)
}

fn replay_queries(window: bool) {
    for row in rows("query") {
        let [name, mode, doc, separator, labels, at, implicit, explicit] = row.as_slice() else {
            panic!("invalid fixture row: {row:?}");
        };
        if name.starts_with("window-") != window {
            continue;
        }
        let state = state(mode, doc, separator);
        let source = source(labels);
        for (explicit, expected) in [(false, implicit), (true, explicit)] {
            let result = source.complete_at(&state, at.parse().unwrap(), explicit);
            let case = format!("{name}, explicit={explicit}");
            if *expected == "-" {
                assert!(result.is_none(), "{case}: {result:?}");
                continue;
            }
            let result = result.unwrap_or_else(|| panic!("{case}: expected {expected}"));
            let (range, text) = expected.split_once('/').unwrap();
            let (from, to) = range.split_once(':').unwrap();
            assert_eq!(
                result.ready.range,
                from.parse().unwrap()..to.parse().unwrap(),
                "{case}"
            );
            assert_eq!(result.prefix, units(text), "{case}");
            assert!(result.ready.filter, "{case}");
            let expected_labels: Vec<_> = labels
                .split(';')
                .filter(|label| *label != "-")
                .map(units)
                .collect();
            assert_eq!(
                result
                    .ready
                    .options
                    .iter()
                    .map(|item| item.label.as_slice())
                    .collect::<Vec<_>>(),
                expected_labels,
                "{case}"
            );
        }
    }
}

#[test]
fn replay_pinned_source_ranges_and_prefixes() {
    replay_queries(false);
}

#[test]
fn replay_pinned_250_unit_window() {
    replay_queries(true);
}

#[test]
fn replay_pinned_whole_range_validity() {
    for row in rows("valid") {
        let [
            name,
            mode,
            doc,
            separator,
            labels,
            from,
            to,
            rendered,
            valid,
        ] = row.as_slice()
        else {
            panic!("invalid fixture row: {row:?}");
        };
        let state = state(mode, doc, separator);
        let source = source(labels);
        let result = source.complete_at(&state, 0, true).unwrap();
        let range = from.parse().unwrap()..to.parse().unwrap();
        assert_eq!(
            state.slice_doc(range.clone()).unwrap(),
            units(rendered),
            "{name}"
        );
        assert_eq!(result.valid_for(&state, range), Ok(*valid == "1"), "{name}");
    }
}

#[test]
fn source_results_feed_the_ready_session_without_rebuilding_options() {
    let state = state("raw", "d83d,de00", "-");
    let label = [0xde00, b'x' as u16];
    let item = Arc::new((&Completion::new(&label)).into());
    let source = ListSource::new(vec![Arc::clone(&item)]);
    let result = source.complete_at(&state, 2, false).unwrap();
    assert_eq!(result.ready.range, 1..2);
    assert_eq!(result.valid_for(&state, 1..2), Ok(true));
    assert_eq!(result.valid_for(&state, 2..3), Err(EditError::InvalidRange));
    assert!(source.complete_at(&state, 3, true).is_none());
    let mut session = CompletionSession::new(true);
    session
        .publish(&state, &[result.ready], MatchMode::Strict, |_, _| {
            Ordering::Equal
        })
        .unwrap();
    assert!(Arc::ptr_eq(&session.rows()[0].item, &item));
    assert_eq!(session.rows()[0].range, 1..2);
}

#[test]
fn registered_lists_keep_identity_order_and_exact_reuse_ranges() {
    let item = Arc::new(PickedCompletion::from(&Completion::new(&[0xde00, 120])));
    let preferred = ListSource::new(vec![item.clone()]).into_source();
    let fallback = source("61").into_source();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd83d, 0xde00]),
        EditorSelection::single(2, 2),
        Extension::group([
            completion_source(fallback.clone()),
            completion_source(preferred.clone()).with_precedence(Precedence::High),
        ]),
    )
    .unwrap();
    let registered = completion_sources_at(&state, 2).unwrap();
    assert_eq!(registered.len(), 2);
    assert!(Arc::ptr_eq(&registered[0], &preferred));
    assert!(Arc::ptr_eq(&registered[1], &fallback));
    assert!(completion_sources_at(&state, 3).unwrap().is_empty());
    let result = registered[0](&state, 2, false).unwrap().unwrap();
    assert_eq!(result.from, 1);
    assert_eq!(result.to, None);
    assert!(Arc::ptr_eq(&result.options[0], &item));
    assert_eq!(result.is_valid_for(&state, 1..2), Ok(true));
    assert_eq!(result.is_valid_for(&state, 0..2), Ok(false));
    assert_eq!(
        result.is_valid_for(&state, 2..3),
        Err(EditError::InvalidRange)
    );
    assert!(registered[1](&state, 2, false).unwrap().is_none());
}
