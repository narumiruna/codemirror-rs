use codemirror_autocomplete::autocomplete::utf16::*;
use codemirror_state::utf16::{
    Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

#[test]
fn selectors_follow_the_retained_state_not_the_current_view() {
    let slot = Compartment::new();
    let clock = Arc::new(AtomicU64::new(0));
    let time = clock.clone();
    let initial = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([
            autocompletion_with(
                Default::default(),
                move || Duration::from_millis(time.load(Relaxed)),
                compare_completions,
            ),
            slot.of(override_completion_sources(Arc::from([
                CompletionProvider::Sync(Arc::new(|_, _, _| {
                    Ok(Some(CompletionSourceResult {
                        from: 0,
                        to: None,
                        options: ["one", "two"]
                            .map(|s| {
                                Arc::new(PickedCompletion::from(&Completion::new(
                                    &s.encode_utf16().collect::<Vec<_>>(),
                                )))
                            })
                            .into(),
                        valid_for: None,
                        filter: false,
                        commit_characters: vec![],
                    }))
                })),
            ]))),
        ]),
    )
    .unwrap();
    let mut states = vec![initial.clone()];
    let mut view = EditorView::new(initial);
    let dispatch = |v: &mut EditorView, e| {
        v.dispatch(&[TransactionSpec {
            effects: &[e],
            ..Default::default()
        }])
        .unwrap()
        .state()
        .clone()
    };
    states.push(dispatch(&mut view, completion_active_effect(true)));
    clock.store(100, Relaxed);
    ViewCompletions::poll(&mut view).unwrap();
    states.push(view.state().clone());
    states.push(dispatch(&mut view, set_selected_completion(Some(1))));
    let branch = view
        .state()
        .prepare_transaction(&[TransactionSpec {
            effects: &[set_selected_completion(Some(0))],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    states.push(dispatch(
        &mut view,
        slot.reconfigure(override_deferred_completion_source(
            DeferredCompletionSource::new(false, |_| {}),
        )),
    ));
    states.push(dispatch(&mut view, completion_active_effect(false)));
    drop(view);
    states.push(branch);
    let mut lines = states
        .iter()
        .map(|s| {
            let status = match completion_status(s) {
                CompletionStatus::Inactive => "-",
                CompletionStatus::Active => "active",
                CompletionStatus::Pending => "pending",
            };
            let rows = current_completions(s)
                .iter()
                .map(|i| String::from_utf16_lossy(&i.label))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{status}|{rows}|{}|{}",
                selected_completion_index(s).map_or("-".into(), |i| i.to_string()),
                selected_completion(s).map_or("-".into(), |i| String::from_utf16_lossy(&i.label))
            )
        })
        .collect::<Vec<_>>();
    lines.push(format!(
        "same-options {}",
        Arc::ptr_eq(
            &current_completions(&states[2]),
            &current_completions(states.last().unwrap())
        )
    ));
    assert_eq!(
        lines.join("\n"),
        include_str!("fixtures/historical_state.txt").trim_end()
    );
}
