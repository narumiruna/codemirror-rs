use std::time::Duration;

use codemirror_rs::{
    EditError, Precedence, Transaction,
    autocomplete::AutocompleteCommand::{DeleteBracketPair, StartCompletion},
    commands::bindings::CommandId::{self, CursorDocEnd, SimplifySelection},
    search::SearchAction::{self, *},
    setup::SetupCommand::{self, *},
    utf16::{
        CandidateFilterResult, ChangeSet, EditorSelection, EditorState, Extension, StateConfig,
        Text, TextInput, TransactionPlan, TransactionSpec,
        command_keys::{
            CommandHostAction, CommandKeyContext, CommandKeyDispatcher, CommandKeyError,
        },
        search::{
            RegExpCommandError, SearchOptions, SearchPanelInput, SearchQuery, StockSearchPanel,
            get_search_panel, get_search_query, search_panel_factory, search_panel_id,
            search_panel_open, set_search_query,
        },
        setup::{basic_setup, minimal_setup},
        view::{
            EditorView, ScrollStrategy,
            keymap::{
                KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, keymap_input, keymap_inputs,
            },
            panels::{Panel, PanelFactory, PanelPlacement, panel_groups},
        },
    },
};
use serde_json::{Value, json};

fn range(value: &Value) -> EditorSelection {
    let [anchor, head] = serde_json::from_value::<[usize; 2]>(value.clone()).unwrap();
    EditorSelection::single(anchor, head)
}

#[test]
fn replay_pinned_search_keys() {
    for line in include_str!("fixtures/utf16_basic_setup_search_keys.jsonl").lines() {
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
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Text(&doc),
                range(&row["initial"]),
                Extension::group([
                    if name == "minimal" {
                        minimal_setup()
                    } else {
                        basic_setup()
                    },
                    StateConfig::default()
                        .with_read_only(name == "selection")
                        .into(),
                ]),
            )
            .unwrap(),
        );
        let mut keys = CommandKeyDispatcher::new(platform);
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let label = format!("{platform:?}/{name}/{i}");
            if !step["select"].is_null() {
                view.dispatch(&[TransactionSpec {
                    selection: Some(&range(&step["select"])),
                    ..Default::default()
                }])
                .unwrap();
            }
            if let Some(query) = step["query"].as_str() {
                let query = SearchQuery::from_input(
                    &query.encode_utf16().collect::<Vec<_>>(),
                    SearchOptions {
                        regexp: step["regexp"].as_bool().unwrap_or(false),
                        ..Default::default()
                    },
                );
                view.dispatch(&[TransactionSpec {
                    effects: &[set_search_query(query)],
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
                    alt: mods.contains('a'),
                    shift: mods.contains('s'),
                },
                platform,
            );
            let search_panel_input = match step["input"].as_str() {
                Some("focused") => SearchPanelInput::Focused,
                Some("unfocused") => SearchPanelInput::Unfocused,
                None => SearchPanelInput::Missing,
                input => panic!("unknown input {input:?}"),
            };
            let start = view.state().clone();
            let now = Duration::from_millis(100 + i as u64);
            let output = keys
                .dispatch_with_context(
                    &mut view,
                    step["scope"].as_str().unwrap_or("editor"),
                    event,
                    now,
                    CommandKeyContext {
                        search_panel_input,
                        search_panel_has_focus: step["inside"] == true,
                        ..Default::default()
                    },
                )
                .unwrap();
            let host = output.host_action.map(|kind| match kind {
                CommandHostAction::SelectSearchInput => "select",
                CommandHostAction::FocusAndSelectSearchInput => "focus+select",
                CommandHostAction::FocusEditor => "editor",
                CommandHostAction::OpenGotoLine => "goto",
                CommandHostAction::FocusLintPanel
                | CommandHostAction::ShowLintHover
                | CommandHostAction::StartCompletion => {
                    panic!("{label}: unexpected host action")
                }
            });
            assert_eq!(output.key.handled, step["handled"], "{label}");
            assert_eq!(output.key.stop_propagation, step["stop"], "{label}");
            assert_eq!(json!(host), step["host"], "{label}");
            assert_eq!(search_panel_open(view.state()), step["open"], "{label}");
            assert_eq!(
                get_search_panel::<StockSearchPanel>(&view).is_some(),
                step["open"],
                "{label}"
            );
            assert!(!view.focused(), "{label}: the adapter cannot move focus");
            assert_eq!(
                json!(view.state().text().to_lines()),
                row["lines"],
                "{label}"
            );
            assert_eq!(
                json!(get_search_query(view.state()).search()),
                step["queryUnits"],
                "{label}"
            );
            let selection = view.state().selection();
            let ranges: Vec<_> = selection
                .ranges()
                .iter()
                .map(|r| [r.anchor(), r.head()])
                .collect();
            assert_eq!(json!(ranges), step["selection"], "{label}");
            assert_eq!(json!(selection.main_index()), step["main"], "{label}");
            let tx = output.update.as_ref().map(|update| {
                let [step] = update.transactions() else {
                    panic!("{label}: expected one transaction")
                };
                assert!(step.start().same_snapshot(&start));
                assert!(update.state().same_snapshot(view.state()));
                let tx = step.transaction();
                if tx
                    .annotation(Transaction::user_event_annotation())
                    .map(String::as_str)
                    == Some("select.search")
                {
                    let target = view.take_scroll_target().unwrap();
                    assert_eq!(target.range, view.state().selection().main());
                    assert_eq!(target.y, ScrollStrategy::Nearest);
                }
                assert_eq!(
                    tx.annotation(Transaction::time_annotation()),
                    Some(&(now.as_millis() as u64))
                );
                json!({"event": tx.annotation(Transaction::user_event_annotation()),
                    "announce": update.announcements().collect::<Vec<_>>()})
            });
            assert_eq!(json!(tx), step["tx"], "{label}");
            if tx.is_none() {
                assert!(view.state().same_snapshot(&start), "{label}");
                if (name == "stock" && i == 2) || (name == "guards" && i == 3) {
                    let action = if name == "stock" {
                        OpenSearchPanel
                    } else {
                        FindNext
                    };
                    assert_eq!(output.setup_command, Some(Search(action)), "{label}");
                } else if let Some(host) = host {
                    let action = if host == "goto" { GotoLine } else { FindNext };
                    assert_eq!(output.setup_command, Some(Search(action)), "{label}");
                } else {
                    assert_eq!(output.setup_command, None, "{label}");
                }
            }
            if name == "selection" && key == "Escape" && step["scope"].is_null() {
                assert_eq!(output.command, Some(SimplifySelection));
                assert_eq!(output.setup_command, None);
            }
        }
    }
}

fn view(extensions: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[99, 97, 116, 32, 99, 97, 116]),
            EditorSelection::single(0, 3),
            extensions,
        )
        .unwrap(),
    )
}

fn ctrl(key: &str) -> KeyEvent<'_> {
    KeyEvent::new(
        key,
        KeyModifiers {
            control: true,
            ..Default::default()
        },
    )
}

#[test]
fn mixed_groups_keep_pinned_order_and_declines_fall_through() {
    let higher = keymap_input(vec![KeyBinding::new("Mod-f", Editor(CursorDocEnd))])
        .with_precedence(Precedence::High);
    let lower = keymap_input(vec![
        KeyBinding {
            stop_propagation: true,
            ..KeyBinding::new("F3", CursorDocEnd)
        },
        KeyBinding {
            key: Some("Mod-g".into()),
            stop_propagation: true,
            ..KeyBinding::default()
        },
    ])
    .with_precedence(Precedence::Low);
    let mut view = view(Extension::group([basic_setup(), lower, higher]));
    let groups = keymap_inputs(view.state()).unwrap();
    let ids: Vec<_> = groups
        .iter()
        .map(|group| {
            if let Some(keys) = group
                .downcast_ref::<Vec<KeyBinding<codemirror_rs::autocomplete::AutocompleteCommand>>>()
            {
                return Completion(keys[0].run.unwrap());
            }
            group
                .downcast_ref::<Vec<KeyBinding<SetupCommand>>>()
                .map_or_else(
                    || {
                        Editor(
                            group.downcast_ref::<Vec<KeyBinding<CommandId>>>().unwrap()[0]
                                .run
                                .unwrap(),
                        )
                    },
                    |keys| keys[0].run.unwrap(),
                )
        })
        .collect();
    assert_eq!(
        ids,
        [
            Completion(StartCompletion),
            Editor(CursorDocEnd),
            Completion(DeleteBracketPair),
            Editor(CursorDocEnd)
        ]
    );
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let mut press = |view: &mut EditorView, event| {
        keys.dispatch(view, "editor", event, Duration::ZERO, Default::default())
            .unwrap()
    };
    let result = press(&mut view, ctrl("f"));
    assert_eq!(result.command, Some(CursorDocEnd));
    assert!(!search_panel_open(view.state()));
    let result = press(&mut view, KeyEvent::new("F3", KeyModifiers::default()));
    assert_eq!(result.setup_command, Some(Search(FindNext))); // Search accepts ahead of low.
    assert!(result.key.stop_propagation); // Stop belongs to the effective binding, not the handler.
    assert!(search_panel_open(view.state()));
    let absent = SearchQuery::from_input(&[b'x'.into()], SearchOptions::default());
    view.dispatch(&[TransactionSpec {
        effects: &[set_search_query(absent)],
        ..Default::default()
    }])
    .unwrap();
    let result = press(&mut view, KeyEvent::new("F3", KeyModifiers::default()));
    assert_eq!(result.command, Some(CursorDocEnd)); // Valid query with no match declines.
    assert_eq!(result.setup_command, None);
    assert_eq!(result.host_action, None);
    assert!(result.key.handled && result.key.stop_propagation);

    let start = view.state().clone();
    let result = press(&mut view, ctrl("g"));
    assert!(result.key.handled && result.key.stop_propagation);
    assert!(result.command.is_none() && result.setup_command.is_none());
    assert!(result.update.is_none() && result.host_action.is_none());
    assert!(view.state().same_snapshot(&start));
}

#[test]
fn filtered_open_and_custom_panel_do_not_fake_stock_focus() {
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let open = |keys: &mut CommandKeyDispatcher, view: &mut EditorView| {
        keys.dispatch(
            view,
            "editor",
            ctrl("f"),
            Duration::ZERO,
            Default::default(),
        )
        .unwrap()
    };
    let mut filtered = view(Extension::group([
        basic_setup(),
        StateConfig::default()
            .with_candidate_filter(|candidate| {
                let changes = ChangeSet::of(candidate.start().text().len(), [])?;
                Ok(CandidateFilterResult::Replace(TransactionPlan::new(
                    changes,
                )))
            })
            .into(),
    ]));
    let result = open(&mut keys, &mut filtered);
    assert_eq!(result.setup_command, Some(Search(OpenSearchPanel)));
    assert!(result.update.is_some());
    assert_eq!(result.host_action, None);
    assert!(!search_panel_open(filtered.state()));

    struct Custom;
    impl Panel for Custom {}
    let mut custom = view(Extension::group([
        basic_setup(),
        search_panel_factory(PanelFactory::new(PanelPlacement::Top, |_| Custom)),
    ]));
    let result = open(&mut keys, &mut custom);
    assert_eq!(result.setup_command, Some(Search(OpenSearchPanel)));
    assert_eq!(result.host_action, None);
    assert_eq!(panel_groups(&custom).top, [search_panel_id()]);
    assert!(get_search_panel::<Custom>(&custom).is_some());
    let result = open(&mut keys, &mut custom);
    assert_eq!(result.setup_command, Some(Search(OpenSearchPanel)));
    assert!(result.update.is_none());
    assert_eq!(result.host_action, None);
}

#[test]
fn search_errors_do_not_run_the_next_binding() {
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[97, 124, 124, 98]),
            EditorSelection::single(0, 3),
            Extension::group([
                basic_setup(),
                StateConfig::default()
                    .with_line_separator(&[124, 124])
                    .into(),
                keymap_input(vec![KeyBinding::new("Mod-Shift-l", CursorDocEnd)]),
            ]),
        )
        .unwrap(),
    );
    let start = view.state().clone();
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let error = keys
        .dispatch(
            &mut view,
            "editor",
            KeyEvent::new(
                "l",
                KeyModifiers {
                    control: true,
                    shift: true,
                    ..Default::default()
                },
            ),
            Duration::ZERO,
            Default::default(),
        )
        .unwrap_err();
    assert_eq!(
        error,
        CommandKeyError::Search {
            action: SearchAction::SelectSelectionMatches,
            error: RegExpCommandError::Edit(EditError::InvalidSelection)
        }
    );
    assert!(view.state().same_snapshot(&start));
}
