use std::sync::Arc;

use codemirror_history::utf16::{installed_history, redo, undo};
use codemirror_state::{
    EditError, Transaction,
    utf16::{
        CandidateFilterResult, Change, ChangeSet, EditorSelection, EditorState, Extension,
        StateConfig, StateEffect, Text, TextInput, TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{
    EditorView, TransactionStep, ViewUpdate,
    panels::{
        DialogCompletion, DialogConfig, DialogFocus, DialogFocusTarget, DialogId, DialogInput,
        DialogInputKind, DialogOutcome, DialogSubmission, Panel, PanelFactory, PanelPlacement,
        SHOW_PANEL, dialog_completions, dialog_history, dialog_panel, get_dialog, get_panel,
        panel_groups, show_dialog,
    },
};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn view(extension: impl Into<Extension>) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[0xd83d, 0xdca9, 0xd800]),
            EditorSelection::single(0, 0),
            extension.into(),
        )
        .unwrap(),
    )
}

fn open(view: &mut EditorView, config: DialogConfig) -> DialogId {
    let request = show_dialog(view.state(), config);
    let update = view.dispatch(&[request.transaction()]).unwrap();
    assert!(dialog_completions(&update).next().is_none());
    request.id
}

fn effects(view: &mut EditorView, effects: &[StateEffect]) -> ViewUpdate {
    view.dispatch(&[TransactionSpec {
        effects,
        ..TransactionSpec::default()
    }])
    .unwrap()
}

fn current(view: &EditorView) -> DialogId {
    get_dialog(view, &units("cm-dialog")).unwrap().id()
}

#[test]
fn exact_prompt_data_and_stack_use_the_live_panel_registry() {
    struct Ordinary;
    impl Panel for Ordinary {}
    let ordinary = PanelFactory::new(PanelPlacement::Bottom, |_| Ordinary);
    let close = vec![0xdfff, 0, 60];
    let mut view = view(Extension::group([
        SHOW_PANEL.of(Some(ordinary.clone())),
        StateConfig::default()
            .with_phrases(Arc::new([(units("close"), close.clone())].into()))
            .into(),
    ]));
    let mut label = units("<b>prompt</b>");
    label.extend([0xd800, 0, 0xd83d, 0xdca9, 0xdc00]);
    let class = vec![0xdfff, 0x61];
    let config = DialogConfig {
        label,
        classes: vec![class.clone()],
        input: Some(DialogInput {
            kind: DialogInputKind::Password,
            name: vec![0xd800, 0],
            value: vec![13, 10, 0, 0xdc00],
        }),
        submit_label: vec![0xd800, 0x3c, 0xdc00],
        focus: DialogFocus::First,
        ..DialogConfig::default()
    };
    let request = show_dialog(view.state(), config.clone());
    assert!(get_dialog(&view, &class).is_none());
    assert_eq!(panel_groups(&view).bottom, [ordinary.id()]);
    view.dispatch(&[request.transaction()]).unwrap();
    let first = request.id;
    let first_panel = get_dialog(&view, &class).unwrap();
    assert_eq!(first_panel.id(), first);
    assert_eq!(first_panel.config(), &config);
    assert_eq!(first_panel.close_label(), close);
    assert_eq!(
        first_panel.initial_focus(),
        Some(DialogFocusTarget::SelectInput)
    );
    let first_ptr = std::ptr::from_ref(first_panel);

    let top = open(
        &mut view,
        DialogConfig {
            placement: PanelPlacement::Top,
            classes: vec![class.clone()],
            focus: DialogFocus::First,
            ..DialogConfig::default()
        },
    );
    assert_eq!(get_dialog(&view, &class).unwrap().id(), top);
    assert_eq!(get_dialog(&view, &units("cm-panel")).unwrap().id(), top);
    assert_eq!(current(&view), top);
    let top_panel = dialog_panel(&view, top.panel_id()).unwrap();
    assert_eq!(
        top_panel.initial_focus(),
        Some(DialogFocusTarget::SubmitButton)
    );
    assert_eq!(top_panel.config().submit_label, units("OK"));
    assert_eq!(panel_groups(&view).top, [top.panel_id()]);
    assert!(dialog_panel(&view, ordinary.id()).is_none());
    assert!(get_panel::<Ordinary>(&view, &ordinary).is_some());

    let bottom = open(
        &mut view,
        DialogConfig {
            input: Some(DialogInput::default()),
            ..DialogConfig::default()
        },
    );
    let bottom_panel = dialog_panel(&view, bottom.panel_id()).unwrap();
    assert!(bottom_panel.initial_focus().is_none());
    assert_eq!(
        bottom_panel.config().input.as_ref().unwrap().name,
        units("input")
    );
    assert_eq!(current(&view), bottom);
    assert_eq!(get_dialog(&view, &class).unwrap().id(), top);
    assert!(get_dialog(&view, &units("cm-dialog cm-panel")).is_none());
    assert_eq!(
        panel_groups(&view).bottom,
        [ordinary.id(), bottom.panel_id(), first.panel_id()]
    );
    assert_eq!(
        std::ptr::from_ref(dialog_panel(&view, first.panel_id()).unwrap()),
        first_ptr
    );

    let closed = effects(&mut view, &[top.close()]);
    assert_eq!(get_dialog(&view, &class).unwrap().id(), first);
    assert_eq!(
        dialog_completions(&closed).collect::<Vec<_>>(),
        [DialogCompletion {
            id: top,
            outcome: DialogOutcome::Dismissed,
            restore_editor_focus_if_inside: false,
        }]
    );
    let dismissed = effects(&mut view, &[Extension::default().reconfigure()]);
    assert_eq!(
        dialog_completions(&dismissed)
            .map(|completion| completion.id)
            .collect::<Vec<_>>(),
        [bottom, first]
    );
    assert!(panel_groups(&view).bottom.is_empty());
    assert!(get_dialog(&view, &class).is_none());
    let reopened = open(&mut view, config);
    assert_ne!(first, reopened);
    assert_eq!(current(&view), reopened);
}

#[test]
fn speculative_finishes_do_not_publish_and_an_accepted_submit_can_edit() {
    let mut view = view(StateConfig::default().with_candidate_filter(|candidate| {
        // Force the dialog field to evaluate before deciding whether to accept.
        candidate.state()?;
        if candidate.plan().is_user_event("reject") {
            return Err(EditError::MismatchedSnapshot);
        }
        if candidate.plan().is_user_event("strip") {
            let mut replacement = candidate.plan().clone();
            replacement.effects.clear();
            Ok(CandidateFilterResult::Replace(replacement))
        } else {
            Ok(CandidateFilterResult::Keep)
        }
    }));
    let request = show_dialog(view.state(), DialogConfig::default());
    view.dispatch(&[TransactionSpec {
        user_event: Some("strip"),
        ..request.transaction()
    }])
    .unwrap();
    assert!(get_dialog(&view, &units("cm-dialog")).is_none());
    view.dispatch(&[request.transaction()]).unwrap();
    let id = request.id;
    let submission = DialogSubmission {
        fields: vec![
            (vec![0xd800, 0], vec![0xdc00, 13, 10]),
            (vec![0xd800, 0], vec![0xd83d, 0xdca9, 0xdfff]),
        ],
    };
    let finishes = [
        id.submit(submission.clone()),
        id.cancel(),
        id.submit(DialogSubmission::default()),
    ];
    for event in ["strip", "reject"] {
        let update = view.dispatch(&[TransactionSpec {
            effects: &finishes,
            user_event: Some(event),
            ..TransactionSpec::default()
        }]);
        if event == "strip" {
            assert!(dialog_completions(&update.unwrap()).next().is_none());
        } else {
            assert_eq!(update.unwrap_err(), EditError::MismatchedSnapshot);
        }
        assert_eq!(current(&view), id);
        assert_eq!(
            view.state().text().to_lines(),
            [vec![0xd83d, 0xdca9, 0xd800]]
        );
    }
    let inserted = Text::from_lines(&[&[0xdc01, 0]]).unwrap();
    let changes = ChangeSet::of(3, [Change::new(1..1, inserted)]).unwrap();
    let update = view
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            effects: &finishes,
            ..TransactionSpec::default()
        }])
        .unwrap();
    assert_eq!(
        view.state().text().to_lines(),
        [vec![0xd83d, 0xdc01, 0, 0xdca9, 0xd800]]
    );
    assert!(dialog_panel(&view, id.panel_id()).is_none());
    assert_eq!(
        dialog_completions(&update).collect::<Vec<_>>(),
        [DialogCompletion {
            id,
            outcome: DialogOutcome::Submitted(submission),
            restore_editor_focus_if_inside: true,
        }]
    );
    assert!(
        dialog_completions(&effects(&mut view, &finishes))
            .next()
            .is_none()
    );
}

#[test]
fn batch_reports_follow_accepted_steps_and_reconfiguration_wins_over_submit() {
    let mut view = view(Extension::default());
    let first = open(&mut view, DialogConfig::default());
    let second = open(&mut view, DialogConfig::default());
    let make_step = |state: &EditorState, effects: &[StateEffect]| {
        TransactionStep::apply(
            state
                .prepare_transaction(&[TransactionSpec {
                    effects,
                    ..TransactionSpec::default()
                }])
                .unwrap(),
        )
        .unwrap()
    };
    let a = make_step(view.state(), &[first.cancel()]);
    let b = make_step(
        &a.transaction().state,
        &[
            second.submit(DialogSubmission::default()),
            Extension::default().reconfigure(),
        ],
    );
    let update = view.update([a, b]).unwrap().unwrap();
    assert_eq!(
        dialog_completions(&update).collect::<Vec<_>>(),
        [
            DialogCompletion {
                id: first,
                outcome: DialogOutcome::Dismissed,
                restore_editor_focus_if_inside: true
            },
            DialogCompletion {
                id: second,
                outcome: DialogOutcome::Dismissed,
                restore_editor_focus_if_inside: false
            },
        ]
    );
    assert!(get_dialog(&view, &units("cm-dialog")).is_none());
}

#[test]
fn history_can_reverse_dialog_edits_without_replaying_form_data() {
    let mut view = view(Extension::group([
        dialog_history(),
        installed_history(Default::default()),
    ]));
    let oldest = open(&mut view, DialogConfig::default());
    let middle = open(
        &mut view,
        DialogConfig {
            label: vec![0xd800],
            ..DialogConfig::default()
        },
    );
    let front = open(&mut view, DialogConfig::default());
    let change = ChangeSet::of(
        3,
        [Change::new(1..1, Text::from_lines(&[&[0xdc00]]).unwrap())],
    )
    .unwrap();
    let submission = DialogSubmission {
        fields: vec![(units("input"), vec![0xdc00])],
    };
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&change)),
        effects: &[middle.submit(submission), oldest.close()],
        ..TransactionSpec::default()
    }])
    .unwrap();
    assert_eq!(panel_groups(&view).bottom, [front.panel_id()]);

    // Unrecorded newer prompts stay above restored entries.
    let request = show_dialog(view.state(), DialogConfig::default());
    view.dispatch(&[TransactionSpec {
        annotations: &[Transaction::add_to_history_annotation().of(false)],
        ..request.transaction()
    }])
    .unwrap();
    let newer = request.id;
    let start = view.state().clone();
    let update = view
        .dispatch_prepared(undo(&start).unwrap().unwrap())
        .unwrap();
    assert_eq!(
        view.state().text().to_lines(),
        [vec![0xd83d, 0xdca9, 0xd800]]
    );
    assert_eq!(
        panel_groups(&view).bottom,
        [
            newer.panel_id(),
            front.panel_id(),
            middle.panel_id(),
            oldest.panel_id()
        ]
    );
    assert_eq!(
        dialog_panel(&view, middle.panel_id())
            .unwrap()
            .config()
            .label,
        [0xd800]
    );
    assert!(dialog_completions(&update).next().is_none());

    let start = view.state().clone();
    let update = view
        .dispatch_prepared(redo(&start).unwrap().unwrap())
        .unwrap();
    assert_eq!(
        view.state().text().to_lines(),
        [vec![0xd83d, 0xdc00, 0xdca9, 0xd800]]
    );
    assert_eq!(
        panel_groups(&view).bottom,
        [newer.panel_id(), front.panel_id()]
    );
    assert_eq!(
        dialog_completions(&update).collect::<Vec<_>>(),
        [
            DialogCompletion {
                id: middle,
                outcome: DialogOutcome::Dismissed,
                restore_editor_focus_if_inside: false
            },
            DialogCompletion {
                id: oldest,
                outcome: DialogOutcome::Dismissed,
                restore_editor_focus_if_inside: false
            },
        ]
    );
}
