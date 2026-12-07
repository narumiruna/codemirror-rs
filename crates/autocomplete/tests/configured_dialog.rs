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
fn reconfigure_strict_selection_comparator_and_empty_override() {
    let clock = Arc::new(AtomicU64::new(0));
    let timer = clock.clone();
    let settings = Compartment::new();
    let over = Compartment::new();
    let options = ["apOne", "apTwo", "alpha"].map(|s| {
        Arc::new(PickedCompletion::from(&Completion::new(
            &s.encode_utf16().collect::<Vec<_>>(),
        )))
    });
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[97, 112]),
        EditorSelection::single(2, 2),
        Extension::group([
            autocompletion_with(
                Default::default(),
                move || Duration::from_millis(timer.load(Relaxed)),
                compare_completions,
            ),
            completion_source(Arc::new(move |_, _, _| {
                Ok(Some(CompletionSourceResult {
                    from: 0,
                    to: None,
                    options: options.clone().into(),
                    filter: true,
                    commit_characters: vec![],
                    valid_for: None,
                }))
            })),
            compare_completion_ties(|a, b| b.label.cmp(a.label)),
            CompletionBehavior {
                filter_strict: Some(false),
                ..Default::default()
            }
            .extension(),
            settings.of(CompletionBehavior {
                filter_strict: Some(true),
                select_on_open: Some(false),
                ..Default::default()
            }
            .extension()),
            over.of(Extension::default()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let mut seen = vec![];
    for reconfigure in [
        None,
        Some(settings.reconfigure(Extension::default())),
        Some(over.reconfigure(override_completion_sources(Arc::from([])))),
        Some(over.reconfigure(Extension::default())),
    ] {
        if let Some(effect) = reconfigure {
            view.dispatch(&[TransactionSpec {
                effects: &[effect],
                ..Default::default()
            }])
            .unwrap();
        }
        view.dispatch(&[TransactionSpec {
            effects: &[completion_active_effect(true)],
            ..Default::default()
        }])
        .unwrap();
        clock.fetch_add(90, Relaxed);
        ViewCompletions::poll(&mut view).unwrap();
        let session = &ViewCompletions::get(&view).unwrap().session;
        let rows = session
            .displayed_rows()
            .iter()
            .map(|r| String::from_utf16_lossy(&r.item.label))
            .collect::<Vec<_>>()
            .join(",");
        seen.push(format!(
            "{} {} [{rows}]",
            match session.status() {
                CompletionStatus::Active => "active",
                CompletionStatus::Pending => "pending",
                CompletionStatus::Inactive => "-",
            },
            session
                .displayed_selection()
                .map_or_else(|| "-".into(), |i| i.to_string())
        ));
        view.dispatch(&[TransactionSpec {
            effects: &[completion_active_effect(false)],
            ..Default::default()
        }])
        .unwrap();
    }
    assert_eq!(
        seen.join("\n"),
        include_str!("fixtures/configured_dialog.txt").trim_end()
    );
}
