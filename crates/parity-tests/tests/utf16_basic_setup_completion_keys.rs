use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, Precedence, Transaction,
    autocomplete::{
        AutocompleteCommand::*,
        utf16::{
            Completion, CompletionSession, MatchMode, PickedCompletion, ReadyCompletionResult,
            picked_completion,
        },
    },
    commands::bindings::CommandId,
    setup::SetupCommand::Completion as Complete,
    utf16::{
        CandidateFilterResult, ChangeSet, EditorSelection, EditorState, Extension, SelectionRange,
        StateConfig, StateField, TextInput, TransactionPlan, TransactionSpec,
        command_keys::{
            CommandHostAction, CommandKeyContext, CommandKeyDispatcher, CommandKeyError,
            CompletionKeyContext,
        },
        commands::LineBoundaryGeometry,
        setup::{basic_setup, minimal_setup},
        view::{
            EditorView,
            keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
        },
    },
};
use serde_json::{Value, json};

fn view(doc: &[u16], extension: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(doc),
            EditorSelection::single(2, 2),
            extension,
        )
        .unwrap(),
    )
}

fn publish(session: &mut CompletionSession, view: &EditorView, options: &[Arc<PickedCompletion>]) {
    session
        .publish(
            view.state(),
            &[ReadyCompletionResult {
                range: 0..2,
                options,
                filter: false,
                commit_characters: &[],
            }],
            MatchMode::Strict,
            |_, _| std::cmp::Ordering::Equal,
        )
        .unwrap();
}

fn ready(
    session: &mut CompletionSession,
    opened_at: u64,
    visible_rows: Option<usize>,
) -> CommandKeyContext<'_> {
    CommandKeyContext {
        completion: Some(CompletionKeyContext {
            session,
            opened_at: Duration::from_millis(opened_at),
            visible_rows,
        }),
        ..Default::default()
    }
}

struct Unwrapped;

impl LineBoundaryGeometry for Unwrapped {
    fn line_block_at(&mut self, _: usize) -> Option<Range<usize>> {
        Some(0..3)
    }

    fn move_to_boundary(
        &mut self,
        _: SelectionRange,
        direction: Assoc,
        _: bool,
    ) -> Option<SelectionRange> {
        assert_eq!(direction, Assoc::Before);
        Some(EditorSelection::cursor(0, None, None, None))
    }
}

#[test]
fn replay_pinned_basic_setup_completion_keys() {
    for line in include_str!("fixtures/utf16_basic_setup_completion_keys.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let platform = match row["platform"].as_str().unwrap() {
            "linux" => KeyPlatform::Linux,
            "mac" => KeyPlatform::Mac,
            "windows" => KeyPlatform::Windows,
            other => panic!("unknown platform: {other}"),
        };
        let scenario = row["scenario"].as_str().unwrap();
        let mut extensions = vec![if scenario == "minimal" {
            minimal_setup()
        } else {
            basic_setup()
        }];
        match scenario {
            "read-only" => extensions.push(StateConfig::default().with_read_only(true).into()),
            "filtered" => extensions.push(
                StateConfig::default()
                    .with_candidate_filter(|candidate| {
                        assert!(candidate.plan().annotation(picked_completion()).is_some());
                        Ok(CandidateFilterResult::Replace(TransactionPlan::new(
                            ChangeSet::of(candidate.start().text().len(), [])?,
                        )))
                    })
                    .into(),
            ),
            "custom-highest" | "custom-high" => {
                extensions.insert(
                    0,
                    keymap_input(vec![KeyBinding {
                        stop_propagation: true,
                        ..KeyBinding::new("ArrowDown", CommandId::CursorDocEnd)
                    }])
                    .with_precedence(if scenario == "custom-highest" {
                        Precedence::Highest
                    } else {
                        Precedence::High
                    }),
                );
            }
            _ => {}
        }
        let doc: Vec<u16> = serde_json::from_value(row["doc"].clone()).unwrap();
        let mut view = view(&doc, Extension::group(extensions));
        let mut session = CompletionSession::new(!scenario.starts_with("unselected"));
        // Minimal Setup does not bind these commands even with a ready session.
        if scenario != "start" {
            let options: Vec<(Vec<u16>, Vec<u16>)> =
                serde_json::from_value(row["options"].clone()).unwrap();
            let options: Vec<_> = options
                .iter()
                .map(|(label, insert)| {
                    Arc::new(PickedCompletion::from(&Completion {
                        insert: Some(insert),
                        ..Completion::new(label)
                    }))
                })
                .collect();
            publish(&mut session, &view, &options);
        }
        let mut keys = CommandKeyDispatcher::new(platform);
        for step in row["steps"].as_array().unwrap() {
            let (key, code, flags): (String, u16, String) =
                serde_json::from_value(step["key"].clone()).unwrap();
            let tag = format!("{platform:?}/{scenario}/{step}");
            let event = KeyEvent::from_legacy_key_code(
                Some(&key),
                code,
                KeyModifiers {
                    control: flags.contains('c'),
                    meta: flags.contains('m'),
                    alt: flags.contains('a'),
                    shift: flags.contains('s'),
                },
                platform,
            );
            let mut boundary = Unwrapped;
            let start = view.state().clone();
            let mut context = ready(
                &mut session,
                100,
                step["visible"].as_u64().map(|n| n as usize),
            );
            if scenario == "home" {
                context.geometry.line_boundary = Some(&mut boundary);
            }
            let output = keys
                .dispatch_with_context(
                    &mut view,
                    step["scope"].as_str().unwrap_or("editor"),
                    event,
                    Duration::from_millis(100 + step["age"].as_u64().unwrap_or(100)),
                    context,
                )
                .unwrap();
            let movement = match key.as_str() {
                "ArrowDown" => Some(Complete(NextCompletion)),
                "ArrowUp" => Some(Complete(PreviousCompletion)),
                "PageDown" => Some(Complete(NextCompletionPage)),
                "PageUp" => Some(Complete(PreviousCompletionPage)),
                _ => None,
            };
            let route = step["route"].as_str();
            assert_eq!(output.key.handled, step["handled"], "{tag}");
            assert_eq!(output.key.stop_propagation, step["stop"], "{tag}");
            assert_eq!(
                output.setup_command,
                match route {
                    Some("start") => Some(Complete(StartCompletion)),
                    Some("close") => Some(Complete(CloseCompletion)),
                    Some("move") => Some(movement.unwrap()),
                    Some("pick" | "filtered") => Some(Complete(AcceptCompletion)),
                    _ => None,
                },
                "{tag}"
            );
            assert_eq!(
                output.host_action,
                (route == Some("start")).then_some(CommandHostAction::StartCompletion),
                "{tag}"
            );
            if route == Some("editor") {
                assert_eq!(
                    output.command,
                    Some(match key.as_str() {
                        "Home" => CommandId::CursorLineBoundaryBackward,
                        "ArrowDown" => CommandId::CursorDocEnd,
                        "Enter" => CommandId::InsertNewlineAndIndent,
                        _ => panic!("{tag}: unexpected editor command"),
                    }),
                    "{tag}"
                );
            } else {
                assert!(output.command.is_none(), "{tag}");
            }
            if matches!(route, Some("editor" | "pick" | "filtered")) {
                let update = output.update.unwrap();
                let [unit] = update.transactions() else {
                    panic!("{tag}: expected one transaction")
                };
                let tx = unit.transaction();
                assert_eq!(
                    json!(view.state().text().to_lines()),
                    step["lines"],
                    "{tag}"
                );
                assert_eq!(
                    view.state().selection().main().head(),
                    step["head"],
                    "{tag}"
                );
                assert_eq!(update.doc_changed(), step["changed"], "{tag}");
                assert_eq!(tx.scroll_into_view, step["scroll"], "{tag}");
                assert_eq!(
                    json!(
                        tx.annotation(picked_completion())
                            .map(|p| String::from_utf16(&p.label).unwrap())
                    ),
                    step["pick"],
                    "{tag}"
                );
                assert_eq!(
                    json!(tx.annotation(Transaction::user_event_annotation())),
                    step["event"],
                    "{tag}"
                );
                // Unlike CM's state field, this host-owned list cannot survive a
                // new snapshot. This includes an accepted but filtered-out pick.
                assert!(!session.is_open_for(view.state()), "{tag}");
                if route != Some("editor") {
                    assert!(session.rows().is_empty(), "{tag}");
                }
            } else {
                // Pin movement/close/start use state effects; the ready adapter
                // changes only the session or reports a request.
                assert!(
                    output.update.is_none() && view.state().same_snapshot(&start),
                    "{tag}"
                );
                if scenario != "minimal" {
                    assert_eq!(json!(session.selected_index()), step["selected"], "{tag}");
                }
            }
        }
    }
}

#[test]
fn installed_driver_starts_without_sources_and_stale_external_rows_decline() {
    let mut view = view(&[65, 66, 67], basic_setup());
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let ctrl_space = KeyEvent::new(
        " ",
        KeyModifiers {
            control: true,
            ..Default::default()
        },
    );
    let result = keys
        .dispatch(
            &mut view,
            "editor",
            ctrl_space,
            Duration::ZERO,
            Default::default(),
        )
        .unwrap();
    assert!(result.key.handled && result.host_action.is_none());
    assert!(result.update.is_some());
    let mut session = CompletionSession::new(true);
    publish(
        &mut session,
        &view,
        &[Arc::new(PickedCompletion::from(&Completion::new(&[88])))],
    );
    // Equal content and selection, but a distinct snapshot.
    view.dispatch(&[TransactionSpec::default()]).unwrap();
    for key in ["ArrowDown", "PageDown", "Escape", "Enter"] {
        let result = keys
            .dispatch_with_context(
                &mut view,
                "editor",
                KeyEvent::new(key, Default::default()),
                Duration::from_millis(100),
                ready(&mut session, 0, None),
            )
            .unwrap();
        assert_eq!(result.setup_command, None, "{key}");
        assert_eq!(
            result.command,
            (key == "Enter").then_some(CommandId::InsertNewlineAndIndent)
        );
        assert_eq!(session.selected_index(), Some(0), "{key}");
    }
}

#[test]
fn pick_uses_the_prepared_result_and_closes_only_after_successful_dispatch() {
    for fails in [false, true] {
        let evaluations = Arc::new(AtomicUsize::new(0));
        let filters = Arc::new(AtomicUsize::new(0));
        let field = StateField::new(|_| Ok(()), {
            let evaluations = evaluations.clone();
            move |_, update| {
                assert!(
                    update
                        .transaction()
                        .annotation(picked_completion())
                        .is_some()
                );
                evaluations.fetch_add(1, Relaxed);
                if fails {
                    Err(ConfigurationError::InvalidFieldData)
                } else {
                    Ok(())
                }
            }
        });
        let config = StateConfig::default()
            .with_field(&field)
            .with_candidate_filter({
                let filters = filters.clone();
                move |candidate| {
                    filters.fetch_add(1, Relaxed);
                    assert_eq!(
                        candidate.plan().annotation(Transaction::time_annotation()),
                        Some(&123)
                    );
                    if !fails {
                        // A second evaluation on publication would run the field twice.
                        candidate.state()?;
                    }
                    Ok(CandidateFilterResult::Keep)
                }
            });
        let mut view = view(
            &[65, 66, 67],
            Extension::group([basic_setup(), config.into()]),
        );
        let start = view.state().clone();
        let mut session = CompletionSession::new(true);
        publish(
            &mut session,
            &view,
            &[Arc::new(PickedCompletion::from(&Completion::new(&[88])))],
        );
        let result = CommandKeyDispatcher::new(KeyPlatform::Linux).dispatch_with_context(
            &mut view,
            "editor",
            KeyEvent::new("Enter", Default::default()),
            Duration::from_millis(123),
            ready(&mut session, 0, None),
        );
        assert_eq!(evaluations.load(Relaxed), 1);
        assert_eq!(filters.load(Relaxed), 1);
        if fails {
            assert!(matches!(
                result,
                Err(CommandKeyError::Setup {
                    id: Complete(AcceptCompletion),
                    error: EditError::Configuration(ConfigurationError::InvalidFieldData)
                })
            ));
            assert!(view.state().same_snapshot(&start) && session.is_open_for(&start));
        } else {
            let output = result.unwrap();
            assert!(output.key.handled && output.update.unwrap().doc_changed());
            assert!(session.rows().is_empty());
        }
    }
}
