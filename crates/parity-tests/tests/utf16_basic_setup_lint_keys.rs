use std::time::Duration;

use codemirror_rs::{
    EditError, Precedence, Transaction,
    commands::bindings::CommandId::{CursorDocEnd, ToggleTabFocusMode},
    lint::{
        LintCommand::{NextDiagnostic, OpenPanel},
        Severity,
        utf16::batch::{
            Diagnostic, diagnostic_count,
            panel::{get_lint_panel, lint_panel_id, lint_panel_open},
            set_diagnostics,
        },
    },
    setup::SetupCommand::{Editor, Lint},
    utf16::{
        CandidateFilterResult, ChangeSet, Compartment, EditorSelection, EditorState, Extension,
        StateConfig, Text, TextInput, TransactionPlan, TransactionSpec,
        command_keys::{
            CommandHostAction, CommandKeyDispatcher, CommandKeyError, CommandKeyResult,
        },
        setup::{basic_setup, minimal_setup},
        view::{
            EditorView,
            keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
            panels::panel_groups,
        },
    },
};
use serde_json::{Value, json};

fn make_view(doc: TextInput<'_>, selection: EditorSelection, extensions: Extension) -> EditorView {
    EditorView::new(EditorState::new_with_extensions(doc, selection, extensions).unwrap())
}

fn publish_diagnostics(view: &mut EditorView, ranges: Vec<[usize; 2]>) {
    let diagnostics = ranges
        .into_iter()
        .map(|[from, to]| Diagnostic::new(from..to, Severity::Warning, vec![0xdc00]).into())
        .collect();
    let plan = set_diagnostics(view.state(), diagnostics).unwrap();
    view.dispatch(&[plan.as_spec()]).unwrap();
}

#[test]
fn replay_pinned_lint_keys() {
    for line in include_str!("fixtures/utf16_basic_setup_lint_keys.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let platform = match row["platform"].as_str().unwrap() {
            "linux" => KeyPlatform::Linux,
            "mac" => KeyPlatform::Mac,
            "windows" => KeyPlatform::Windows,
            name => panic!("unknown platform {name}"),
        };
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let [anchor, head] = serde_json::from_value::<[usize; 2]>(row["initial"].clone()).unwrap();
        let setup = Compartment::new();
        let mut config = StateConfig::default().with_read_only(name == "read-only");
        if name == "filtered" {
            config = config.with_candidate_filter(|candidate| {
                let changes = ChangeSet::of(candidate.start().text().len(), [])?;
                Ok(CandidateFilterResult::Replace(TransactionPlan::new(
                    changes,
                )))
            });
        }
        let mut view = make_view(
            TextInput::Text(&doc),
            EditorSelection::single(anchor, head),
            Extension::group([
                setup.of(if name == "minimal" {
                    minimal_setup()
                } else {
                    basic_setup()
                }),
                config.into(),
            ]),
        );
        let ranges = serde_json::from_value::<Vec<[usize; 2]>>(row["diagnostics"].clone()).unwrap();
        if !ranges.is_empty() {
            publish_diagnostics(&mut view, ranges);
        }
        let mut keys = CommandKeyDispatcher::new(platform);
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let label = format!("{platform:?}/{name}/{i}");
            if step["remove"] == true {
                view.dispatch(&[TransactionSpec {
                    effects: &[setup.reconfigure(Extension::group([]))],
                    ..Default::default()
                }])
                .unwrap();
            }
            let (key, code, mods): (String, u16, String) =
                serde_json::from_value(step["key"].clone()).unwrap();
            let event = KeyEvent::from_legacy_key_code(
                Some(&key),
                code,
                KeyModifiers {
                    control: mods.contains('c'),
                    meta: mods.contains('m'),
                    shift: mods.contains('s'),
                    ..Default::default()
                },
                platform,
            );
            let start = view.state().clone();
            let now = Duration::from_millis(100 + i as u64);
            let result = keys
                .dispatch(
                    &mut view,
                    step["scope"].as_str().unwrap_or("editor"),
                    event,
                    now,
                    Default::default(),
                )
                .unwrap();
            assert_eq!(result.key.handled, step["handled"], "{label}");
            assert_eq!(result.key.stop_propagation, step["stop"], "{label}");
            let focus = step["focused"] == true;
            let navigation = step["tx"]["selection"] == true;
            assert_eq!(
                result.host_action,
                if focus {
                    Some(CommandHostAction::FocusLintPanel)
                } else if navigation {
                    Some(CommandHostAction::ShowLintHover)
                } else {
                    None
                },
                "{label}"
            );
            assert_eq!(
                result.command,
                (step["tabToggle"] == true).then_some(ToggleTabFocusMode),
                "{label}"
            );
            assert_eq!(
                result.setup_command,
                if focus || (name == "filtered" && i == 0) {
                    Some(Lint(OpenPanel))
                } else if navigation {
                    Some(Lint(NextDiagnostic))
                } else {
                    None
                },
                "{label}"
            );
            assert!(!view.focused(), "{label}: focus belongs to the host");
            let open = step["open"] == true;
            let groups = panel_groups(&view);
            assert_eq!(get_lint_panel(&view).is_some(), open, "{label}");
            assert_eq!(groups.bottom.contains(&lint_panel_id()), open, "{label}");
            assert!(!groups.top.contains(&lint_panel_id()), "{label}");
            let state = view.state();
            assert_eq!(lint_panel_open(state).unwrap(), open, "{label}");
            assert_eq!(
                json!(diagnostic_count(state).unwrap()),
                step["count"],
                "{label}"
            );
            assert_eq!(state.text(), &doc, "{label}");
            let main = state.selection().main();
            assert_eq!(
                json!([main.anchor(), main.head()]),
                step["selection"],
                "{label}"
            );
            let tx = result.update.as_ref().map(|update| {
                let [accepted] = update.transactions() else {
                    panic!("{label}: expected one transaction");
                };
                assert!(accepted.start().same_snapshot(&start), "{label}");
                if let Some(activation) = &result.lint_hover_update {
                    assert!(
                        activation.start_state().same_snapshot(update.state()),
                        "{label}"
                    );
                    assert!(activation.state().same_snapshot(state), "{label}");
                } else {
                    assert!(update.state().same_snapshot(state), "{label}");
                }
                let tx = accepted.transaction();
                if name != "filtered" {
                    assert_eq!(
                        tx.annotation(Transaction::time_annotation()),
                        Some(&(now.as_millis() as u64)),
                        "{label}"
                    );
                }
                json!({"scroll": tx.scroll_into_view, "changed": update.doc_changed(),
                    "selection": accepted.selection_set(), "effects": tx.effects.len()})
            });
            assert_eq!(json!(tx), step["tx"], "{label}");
            if tx.is_none() {
                assert!(state.same_snapshot(&start), "{label}");
            }
        }
    }
}

fn open_key() -> KeyEvent<'static> {
    KeyEvent::from_legacy_key_code(
        Some("M"),
        77,
        KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        },
        KeyPlatform::Linux,
    )
}

fn press(
    keys: &mut CommandKeyDispatcher,
    view: &mut EditorView,
    event: KeyEvent<'_>,
) -> Result<CommandKeyResult, CommandKeyError> {
    keys.dispatch(
        view,
        "editor",
        event,
        Duration::from_millis(50),
        Default::default(),
    )
}

#[test]
fn lint_uses_mixed_precedence_and_f8_can_decline() {
    let higher = keymap_input(vec![KeyBinding::new("Mod-Shift-m", Editor(CursorDocEnd))])
        .with_precedence(Precedence::High);
    let lower = keymap_input(vec![KeyBinding {
        stop_propagation: true,
        ..KeyBinding::new("F8", CursorDocEnd)
    }])
    .with_precedence(Precedence::Low);
    let mut view = make_view(
        TextInput::Units(&[0xd800, 97, 98]),
        EditorSelection::single(0, 0),
        Extension::group([basic_setup(), lower, higher]),
    );
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let result = press(&mut keys, &mut view, open_key()).unwrap();
    assert_eq!(result.command, Some(CursorDocEnd));
    assert!(result.setup_command.is_none() && result.host_action.is_none());
    assert!(!lint_panel_open(view.state()).unwrap());

    let f8 = KeyEvent::new("F8", KeyModifiers::default());
    let result = press(&mut keys, &mut view, f8).unwrap();
    assert_eq!(result.command, Some(CursorDocEnd));
    assert!(result.key.handled && result.key.stop_propagation);

    publish_diagnostics(&mut view, vec![[1, 2]]);
    let result = press(&mut keys, &mut view, f8).unwrap();
    assert_eq!(result.setup_command, Some(Lint(NextDiagnostic)));
    let main = view.state().selection().main();
    assert_eq!((main.anchor(), main.head()), (1, 2));
    assert!(result.key.handled && result.key.stop_propagation);
    let result = press(&mut keys, &mut view, f8).unwrap();
    assert_eq!(result.command, Some(CursorDocEnd));
    assert_eq!(view.state().selection().main().head(), 3);
}

#[test]
fn a_declining_custom_lint_binding_can_still_suppress_default() {
    let binding = KeyBinding {
        prevent_default: true,
        ..KeyBinding::new("Mod-Shift-m", Lint(OpenPanel))
    };
    let mut view = make_view(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([minimal_setup(), keymap_input(vec![binding])]),
    );
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let start = view.state().clone();
    let result = press(&mut keys, &mut view, open_key()).unwrap();
    assert!(result.key.handled && !result.key.stop_propagation);
    assert!(result.command.is_none() && result.setup_command.is_none());
    assert!(result.update.is_none() && result.host_action.is_none());
    assert!(view.state().same_snapshot(&start));
}

#[test]
fn a_checked_lint_error_does_not_try_the_next_binding() {
    let config = StateConfig::default().with_candidate_filter(|candidate| {
        if candidate.plan().effects.is_empty() {
            Ok(CandidateFilterResult::Keep)
        } else {
            Err(EditError::InvalidRange)
        }
    });
    let mut view = make_view(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        Extension::group([
            basic_setup(),
            config.into(),
            keymap_input(vec![KeyBinding::new("Mod-Shift-m", CursorDocEnd)]),
        ]),
    );
    let start = view.state().clone();
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let error = press(&mut keys, &mut view, open_key()).unwrap_err();
    assert_eq!(
        error,
        CommandKeyError::Setup {
            id: Lint(OpenPanel),
            error: EditError::InvalidRange
        }
    );
    assert!(view.state().same_snapshot(&start));
}
