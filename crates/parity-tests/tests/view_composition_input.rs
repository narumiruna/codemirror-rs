use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditError, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    READ_ONLY,
    view::{
        EditorView,
        input::{CompositionInput, CompositionPhase, input_handler, plan_composition_input},
    },
};
use serde_json::{Value, json};

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn state_at(source: &str, anchors: &[usize], main: usize, extra: Extension) -> EditorState {
    let mut state = EditorState::with_extensions(
        source,
        Extension::group([ALLOW_MULTIPLE_SELECTIONS.of(true), extra]),
    )
    .unwrap();
    state
        .set_selection(
            EditorSelection::new(
                anchors
                    .iter()
                    .map(|&p| EditorSelection::cursor(p, None, None, None))
                    .collect(),
                main,
            )
            .unwrap(),
        )
        .unwrap();
    state
}

#[test]
fn default_composition_edits_match_the_pinned_planner() {
    for line in include_str!("fixtures/view_composition_input.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let raw = row["raw"].as_str().unwrap();
        let anchors: Vec<_> = row["anchors"].as_array().unwrap().iter().map(at).collect();
        let mut state = state_at(
            raw,
            &anchors,
            at(&row["main"]),
            input_handler(|_, _| {
                panic!("ordinary typing handlers do not receive a composition plan")
            }),
        );
        let (from, to, text): (usize, usize, String) =
            serde_json::from_value(row["offer"].clone()).unwrap();
        let pair = |key| row[key].as_array().map(|r| (at(&r[0]), at(&r[1])));
        let transaction = plan_composition_input(
            &state,
            CompositionInput {
                range: from..to,
                text: &text,
                selection: pair("selection")
                    .map(|(a, h)| EditorSelection::range(a, h, None, None, None)),
                node: pair("node").map(|(a, b)| a..b),
                phase: if row["first"] == true {
                    CompositionPhase::Start
                } else {
                    CompositionPhase::Continue
                },
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            state.text().as_str(),
            raw,
            "{name}: planning does not mutate state"
        );
        assert_eq!(
            json!(transaction.user_event()),
            row["event"],
            "{name}: event"
        );
        assert_eq!(
            json!(transaction.scroll_into_view()),
            row["scroll"],
            "{name}: scroll"
        );
        let edits: Vec<_> = transaction
            .changes()
            .changes()
            .map(|(r, insert)| json!([r.start, r.end, insert]))
            .collect();
        assert_eq!(json!(edits), row["edits"], "{name}: edits");
        state.update(transaction).unwrap();
        assert_eq!(state.text().as_str(), row["after"], "{name}: text");
        let ranges: Vec<_> = state
            .selection()
            .ranges()
            .iter()
            .map(|r| [r.anchor(), r.head()])
            .collect();
        assert_eq!(json!(ranges), row["ranges"], "{name}: ranges");
        assert_eq!(
            json!(state.selection().main_index()),
            row["afterMain"],
            "{name}: main"
        );
    }
}

#[test]
fn planned_composition_updates_share_one_undo_step() {
    let state = state_at(
        "a\r\na",
        &[1, 4],
        0,
        EditorState::history_config(None, Some(500)),
    );
    let selection = state.selection().clone();
    let mut view = EditorView::<()>::new(state);
    for (range, text, phase, time) in [
        (1..1, "n", CompositionPhase::Start, 100),
        (1..2, "な", CompositionPhase::Continue, 10_000),
    ] {
        let caret = EditorSelection::cursor(range.start + text.len(), None, None, None);
        let plan = plan_composition_input(
            view.state(),
            CompositionInput {
                range,
                text,
                selection: Some(caret),
                node: None,
                phase,
            },
        )
        .unwrap()
        .unwrap();
        view.update(plan.with_time(time), (), |_| (None, ()))
            .unwrap();
    }
    assert_eq!(view.state().text().as_str(), "aな\r\naな");
    assert_eq!(view.undo_depth(), 1);
    assert_eq!(view.undo(), Some(()));
    assert_eq!(view.state().text().as_str(), "a\r\na");
    assert_eq!(view.state().selection(), &selection);
    assert_eq!(view.redo(), Some(()));
    assert_eq!(view.state().text().as_str(), "aな\r\naな");
}

#[test]
fn native_protection_rejects_unrepresentable_primary_edits() {
    let state = state_at("😀\r\nx", &[0], 0, Extension::default());
    let mut input = CompositionInput {
        range: 1..1,
        text: "?",
        selection: None,
        node: None,
        phase: CompositionPhase::Start,
    };
    assert_eq!(
        plan_composition_input(&state, input.clone()).unwrap_err(),
        EditError::InvalidRange
    );
    input.range = 5..5;
    assert_eq!(
        plan_composition_input(&state, input.clone()).unwrap_err(),
        EditError::InvalidRange
    );
    input.range = 0..0;
    input.selection = Some(EditorSelection::cursor(2, None, None, None));
    assert_eq!(
        plan_composition_input(&state, input).unwrap_err(),
        EditError::InvalidSelection
    );
    assert_eq!(state.text().as_str(), "😀\r\nx");

    let state = state_at("x\rY\n", &[3], 0, Extension::default());
    let input = CompositionInput {
        range: 2..3,
        text: "",
        selection: None,
        node: None,
        phase: CompositionPhase::Continue,
    };
    assert_eq!(
        plan_composition_input(&state, input).unwrap_err(),
        EditError::InvalidRange
    );
}

#[test]
fn unrepresentable_secondary_carets_and_explicit_separators_use_only_the_primary_edit() {
    let input = CompositionInput {
        range: 2..3,
        text: "字",
        selection: None,
        node: None,
        phase: CompositionPhase::Start,
    };
    let mut state = state_at("aBx\r\na😀x", &[1, 6], 0, Extension::default());
    // The second change would start inside the astral character.
    let transaction = plan_composition_input(&state, input.clone())
        .unwrap()
        .unwrap();
    assert_eq!(transaction.changes().changes().count(), 1);
    state.update(transaction).unwrap();
    assert_eq!(state.text().as_str(), "aB字\r\na😀x");

    let explicit = state_at("aBx\naBx", &[1, 5], 0, LINE_SEPARATOR.of("||".to_owned()));
    assert_eq!(
        plan_composition_input(&explicit, input.clone())
            .unwrap()
            .unwrap()
            .changes()
            .changes()
            .count(),
        1
    );
    let locked = state_at("aBx\naBx", &[1, 5], 0, READ_ONLY.of(true));
    assert!(plan_composition_input(&locked, input).unwrap().is_none());
}
