use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    autocomplete::{
        MatchMode, Snippet,
        utf16::{
            Completion, CompletionApply, CompletionResult, CompletionSourceSession, ListSource,
            PickedCompletion, completion_source, rank_completions_in_state_by,
            set_selected_completion,
        },
    },
    utf16::{EditorSelection, EditorState, TextInput, TransactionSpec, view::TransactionStep},
};
use serde_json::{Value, json};

#[test]
fn equal_labels_use_native_apply_identity_instead_of_template_equality() {
    let prefix = [102, 111];
    let label = [102, 111, 111];
    let shared = Arc::new(Snippet::parse("${1:foo}${0}"));
    let distinct = Arc::new((*shared).clone());
    let state = EditorState::new_with_extensions(
        TextInput::Units(&prefix),
        EditorSelection::single(2, 2),
        Default::default(),
    )
    .unwrap();
    let base = Completion::new(&label);
    let options = [
        base,
        Completion {
            snippet: Some(&shared),
            ..base
        },
        Completion {
            snippet: Some(&shared),
            info: Some(&[100]),
            ..base
        },
        Completion {
            snippet: Some(&distinct),
            ..base
        },
        Completion {
            insert: Some(&label),
            ..base
        },
        Completion {
            insert: Some(&[]),
            ..base
        },
    ];
    let ids = [
        "text",
        "shared",
        "shared-with-info",
        "distinct",
        "another-text",
        "empty-text",
    ];
    let mut functions = options;
    let shared = CompletionApply::new(|_, _, _| Ok(None));
    let distinct = CompletionApply::new(|_, _, _| Ok(None));
    for (option, action) in functions[1..=3]
        .iter_mut()
        .zip([&shared, &shared, &distinct])
    {
        option.snippet = None;
        option.apply = Some(action);
    }
    for options in [&options, &functions] {
        for row in fixture().filter(|row| row.get("filter").is_some()) {
            let ranked = rank_completions_in_state_by(
                &state,
                &[CompletionResult {
                    range: 0..2,
                    options,
                    filter: row["filter"].as_bool().unwrap(),
                }],
                MatchMode::Fuzzy,
                |a, b| a.label.cmp(b.label),
            )
            .unwrap();
            let names = ranked
                .iter()
                .map(|candidate| {
                    ids[options
                        .iter()
                        .position(|option| std::ptr::eq(option, candidate.completion))
                        .unwrap()]
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(names), row["labels"]);
        }
    }
}

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/completion_ready_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn selection_effect_applies_only_to_open_results_in_effect_order() {
    let options =
        [97, 98, 99].map(|unit| Arc::new(PickedCompletion::from(&Completion::new(&[unit]))));
    let source = ListSource::new(options.into()).into_source();
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        completion_source(source),
    )
    .unwrap();
    let mut session =
        CompletionSourceSession::new(&state, Default::default(), |a, b| a.label.cmp(b.label))
            .unwrap();
    let select = |session: &mut CompletionSourceSession,
                  state: &mut EditorState,
                  indices: &[Option<usize>]| {
        let effects: Vec<_> = indices
            .iter()
            .copied()
            .map(set_selected_completion)
            .collect();
        let step = TransactionStep::apply(
            state
                .prepare_transaction(&[TransactionSpec {
                    effects: &effects,
                    ..Default::default()
                }])
                .unwrap(),
        )
        .unwrap();
        session.update(&step, Duration::from_millis(50)).unwrap();
        *state = step.transaction().state.clone();
    };
    let capture = |session: &CompletionSourceSession| {
        session.ready().map_or(json!([[], null]), |ready| {
            let labels: Vec<_> = ready
                .rows()
                .iter()
                .map(|row| String::from_utf16(&row.item.label).unwrap())
                .collect();
            json!([labels, ready.selected_index()])
        })
    };
    select(&mut session, &mut state, &[Some(0)]);
    let mut trace = vec![capture(&session)];
    assert!(session.start_completion(Duration::ZERO));
    assert!(session.poll(Duration::from_millis(50)).unwrap());
    trace.push(capture(&session));
    for indices in [
        &[Some(2), Some(1)][..],
        &[Some(9)],
        &[None],
        &[],
        &[Some(2)],
    ] {
        select(&mut session, &mut state, indices);
        trace.push(capture(&session));
    }
    let expected = fixture()
        .find_map(|row| row.get("selectionTrace").cloned())
        .unwrap();
    assert_eq!(json!(trace), expected);
}
