use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditError, EditorSelection, EditorState, Extension,
    READ_ONLY, SelectionRange, Text,
    view::input::{InputHandling, ObservedInput, input_handler, plan_observed_input},
};
use serde_json::{Value, json};

fn state(raw: &str, ranges: &[[usize; 2]], main: usize, extensions: Extension) -> EditorState {
    EditorState::create_from_text(
        Text::new(raw),
        Some(
            EditorSelection::new(
                ranges
                    .iter()
                    .map(|&[a, h]| SelectionRange::new(a, h))
                    .collect(),
                main,
            )
            .unwrap(),
        ),
        Extension::group([ALLOW_MULTIPLE_SELECTIONS.of(true), extensions]),
    )
    .unwrap()
}

fn selection(a: usize, h: usize) -> SelectionRange {
    EditorSelection::range(a, h, None, None, None)
}

#[test]
fn observed_input_follows_the_pinned_default_branch_and_resolves_original_bytes() {
    for row in include_str!("fixtures/view_observed_input.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let name = case["name"].as_str().unwrap();
        let raw = case["raw"].as_str().unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(case["ranges"].clone()).unwrap();
        let main: usize = serde_json::from_value(case["main"].clone()).unwrap();
        let mut state = state(raw, &ranges, main, Extension::default());
        let (from, to, text): (usize, usize, String) =
            serde_json::from_value(case["offer"].clone()).unwrap();
        let new_selection: Option<[usize; 2]> =
            serde_json::from_value(case["primary"].clone()).unwrap();
        let atoms: Vec<[usize; 2]> = serde_json::from_value(case["atoms"].clone()).unwrap();
        let atoms: Vec<Range<usize>> = atoms.into_iter().map(|[a, b]| a..b).collect();
        let input = ObservedInput {
            range: from..to,
            text: &text,
            selection: new_selection.map(|[a, h]| selection(a, h)),
            atoms: &atoms,
        };
        let transaction = plan_observed_input(&state, input).unwrap().unwrap();
        let edits: Vec<_> = transaction
            .changes()
            .changes()
            .map(|(range, insert)| json!([range.start, range.end, insert]))
            .collect();
        assert_eq!(json!(edits), case["edits"], "{name}: changes");
        assert_eq!(
            json!(transaction.user_event()),
            case["event"],
            "{name}: event"
        );
        assert_eq!(
            json!(transaction.scroll_into_view()),
            case["scroll"],
            "{name}: scroll"
        );
        state.update(transaction).unwrap();
        assert_eq!(state.text().as_str(), case["after"], "{name}: bytes");
        let ranges: Vec<_> = state
            .selection()
            .ranges()
            .iter()
            .map(|r| {
                let assoc = match r.assoc() {
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                    None => 0,
                };
                json!([r.anchor(), r.head(), assoc])
            })
            .collect();
        assert_eq!(json!(ranges), case["selection"], "{name}: selection");
        assert_eq!(
            json!(state.selection().main_index()),
            case["afterMain"],
            "{name}: main"
        );
    }
}

#[test]
fn ordinary_handlers_see_the_exact_offer_and_share_the_expandable_default() {
    let seen = Arc::new(AtomicUsize::new(0));
    let counter = seen.clone();
    let mut state = state(
        "a\r\nbb\r\nzz",
        &[[0, 5], [7, 9]],
        0,
        input_handler(move |input, default| {
            assert_eq!(input.range(), 3..5);
            assert_eq!(input.text(), "猫");
            assert!(std::ptr::eq(default().unwrap(), default().unwrap()));
            counter.fetch_add(1, Ordering::Relaxed);
            InputHandling::Handled(Some(default().unwrap().clone()))
        }),
    );
    let transaction = plan_observed_input(
        &state,
        ObservedInput {
            range: 3..5,
            text: "猫",
            selection: None,
            atoms: &[],
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(transaction.user_event(), Some("input.type"));
    assert_eq!(seen.load(Ordering::Relaxed), 1);
    state.update(transaction).unwrap();
    assert_eq!(state.text().as_str(), "a\r\n猫\r\na\r\n猫");
}

#[test]
fn observed_input_validates_default_boundaries_and_does_not_edit_read_only_state() {
    let raw = "😀\r\nx";
    let open = state(raw, &[[0, 0]], 0, Extension::default());
    let edit = |range, selection, atoms| ObservedInput {
        range,
        text: "字",
        selection,
        atoms,
    };
    assert_eq!(
        plan_observed_input(&open, edit(1..1, None, &[])).unwrap_err(),
        EditError::InvalidRange
    );
    assert_eq!(
        plan_observed_input(&open, edit(5..5, None, &[])).unwrap_err(),
        EditError::InvalidRange
    );
    let invalid_atom = 1..4;
    assert_eq!(
        plan_observed_input(&open, edit(0..0, None, std::slice::from_ref(&invalid_atom)))
            .unwrap_err(),
        EditError::InvalidRange
    );
    assert_eq!(
        plan_observed_input(&open, edit(0..0, Some(selection(2, 2)), &[])).unwrap_err(),
        EditError::InvalidSelection
    );
    let readonly = state(
        raw,
        &[[0, 0]],
        0,
        Extension::group([
            READ_ONLY.of(true),
            input_handler(|_, _| panic!("read-only")),
        ]),
    );
    assert!(
        plan_observed_input(&readonly, edit(0..0, None, &[]))
            .unwrap()
            .is_none()
    );
    let locked = state("a\rQ\nb", &[[0, 0]], 0, Extension::default());
    assert_eq!(
        plan_observed_input(
            &locked,
            ObservedInput {
                range: 2..3,
                text: "",
                selection: None,
                atoms: &[]
            }
        )
        .unwrap_err(),
        EditError::InvalidRange
    );
    assert_eq!(open.text().as_str(), raw);
    assert_eq!(locked.text().as_str(), "a\rQ\nb");
}
