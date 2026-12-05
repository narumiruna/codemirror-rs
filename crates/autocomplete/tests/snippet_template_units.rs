//! Replay native snippet insertions and picks from @codemirror/autocomplete 6.20.4.

use std::{cmp::Ordering, ops::Range, sync::Arc};

use codemirror_autocomplete::{
    Snippet,
    autocomplete::utf16::{
        Completion, CompletionAction, CompletionSession, MatchMode, PickedCompletion,
        ReadyCompletionResult, picked_completion,
    },
    snippet::utf16::{
        has_next_snippet_field, has_previous_snippet_field, insert_snippet, next_snippet_field,
        previous_snippet_field,
    },
};
use codemirror_state::{
    EditError,
    utf16::{
        EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput, TransactionPlan,
    },
};

#[test]
fn replay_exact_template_units_and_navigation() {
    let mut cases = include_str!("fixtures/snippet_template_units.tsv")
        .lines()
        .peekable();
    while let Some(row) = cases.next() {
        let parts: Vec<_> = row.split('\t').collect();
        let [
            "case",
            name,
            mode,
            sep,
            indent,
            doc,
            selection,
            from,
            to,
            template,
        ] = parts[..]
        else {
            panic!("invalid case row: {row}");
        };
        let mut state = EditorState::new_with_config(
            TextInput::Text(&text(doc)),
            decode_selection(selection),
            StateConfig::new(&[], true).with_line_separator(&units(sep)),
        )
        .unwrap();
        let range = from.parse().unwrap()..to.parse().unwrap();
        let snippet = Snippet::parse_utf16(&units(template));
        let indent = units(indent);
        let mut insertion = Some(match mode {
            "insert" => insert_snippet(&state, &snippet, range, &indent).unwrap(),
            "pick" => pick(&state, snippet, range, indent),
            _ => panic!("invalid mode: {mode}"),
        });
        let mut step = 0;
        while cases.peek().is_some_and(|row| !row.starts_with("case\t")) {
            step += 1;
            let row = cases.next().unwrap();
            let parts: Vec<_> = row.split('\t').collect();
            let [
                command,
                handled,
                scroll,
                doc,
                serialized,
                selection,
                next,
                prev,
            ] = parts[..]
            else {
                panic!("invalid command row: {row}");
            };
            let plan = match command {
                "insert" | "pick" if command == mode => insertion.take(),
                "next" => next_snippet_field(&state).unwrap(),
                "prev" => previous_snippet_field(&state).unwrap(),
                _ => panic!("invalid command: {command}"),
            };
            let label = format!("{name} step {step}: {command}");
            assert_eq!(plan.is_some(), handled == "1", "{label}");
            assert_eq!(
                plan.as_ref().is_some_and(|plan| plan.scroll_into_view),
                scroll == "1",
                "{label}"
            );
            if let Some(plan) = plan {
                state = plan.apply(&state).unwrap().state;
            }
            assert_eq!(state.text().to_lines(), lines(doc), "{label}");
            assert_eq!(
                state.slice_doc(0..state.text().len()).unwrap(),
                units(serialized),
                "{label}"
            );
            assert_eq!(encode_selection(state.selection()), selection, "{label}");
            assert_eq!(
                has_next_snippet_field(&state).unwrap(),
                next == "1",
                "{label}"
            );
            assert_eq!(
                has_previous_snippet_field(&state).unwrap(),
                prev == "1",
                "{label}"
            );
        }
        assert!(insertion.is_none(), "{name}: missing insertion snapshot");
    }
}

fn pick(
    state: &EditorState,
    snippet: Snippet,
    range: Range<usize>,
    indent: Vec<u16>,
) -> TransactionPlan {
    let item = Arc::new(PickedCompletion::from(&Completion::new(&[
        b'x' as u16,
        0xd800,
    ])));
    let mut session = CompletionSession::new(true);
    session
        .publish(
            state,
            &[ReadyCompletionResult {
                range,
                options: std::slice::from_ref(&item),
                filter: false,
                commit_characters: &[],
            }],
            MatchMode::Strict,
            |_, _| Ordering::Equal,
        )
        .unwrap();
    let row = &session.rows()[session.selected_index().unwrap()];
    let pick = session
        .accept_with_action(state, row, &[], |_| {
            Ok(CompletionAction::Snippet {
                snippet,
                indent_unit: indent,
            })
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        pick.plan().annotation(picked_completion()),
        Some(item.as_ref())
    );
    assert!(pick.plan().is_user_event("input.complete"));
    pick.into_plan()
}

#[test]
fn byte_insertion_does_not_round_or_replace_unrepresentable_units() {
    let state = codemirror_state::EditorState::new("");
    let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    assert!(matches!(
        Snippet::parse_utf16(&[0xd800]).insert(&state, 0..0, ""),
        Err(EditError::InvalidRange)
    ));
    let mut inside_pair = vec![0xd83d];
    inside_pair.extend(units("${1}"));
    inside_pair.push(0xde00);
    assert!(matches!(
        Snippet::parse_utf16(&inside_pair).insert(&state, 0..0, ""),
        Err(EditError::InvalidSelection)
    ));
    let template = "${2:🦀}\n\t${1:é} / #{1:名}${0}";
    let (legacy, legacy_session) = Snippet::parse(template).insert(&state, 0..0, "  ").unwrap();
    let (converted, converted_session) = Snippet::parse_utf16(&units(template))
        .insert(&state, 0..0, "  ")
        .unwrap();
    assert_eq!(legacy.changes(), converted.changes());
    assert_eq!(legacy.selection(), converted.selection());
    assert_eq!(legacy_session, converted_session);
}

fn units(value: &str) -> Vec<u16> {
    value
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|unit| u16::from_str_radix(unit, 16).unwrap())
        .collect()
}

fn lines(value: &str) -> Vec<Vec<u16>> {
    value.split('|').map(units).collect()
}

fn text(value: &str) -> Text {
    Text::from_lines(&lines(value).iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn encode_selection(selection: &EditorSelection) -> String {
    let ranges = selection
        .ranges()
        .iter()
        .map(|range| format!("{},{}", range.anchor(), range.head()))
        .collect::<Vec<_>>();
    format!("{}:{}", selection.main_index(), ranges.join(";"))
}

fn decode_selection(value: &str) -> EditorSelection {
    let (main, ranges) = value.split_once(':').unwrap();
    let ranges = ranges
        .split(';')
        .map(|range| {
            let (anchor, head) = range.split_once(',').unwrap();
            SelectionRange::new(anchor.parse().unwrap(), head.parse().unwrap())
        })
        .collect();
    EditorSelection::new(ranges, main.parse().unwrap()).unwrap()
}
