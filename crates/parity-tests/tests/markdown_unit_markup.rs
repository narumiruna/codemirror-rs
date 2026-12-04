use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, Transaction,
    language::markdown::{
        MarkdownConfig, MarkdownNewlineConfig, MarkdownNodeKind, MarkdownUnitNode,
        commonmark_utf16_extension, delete_markup_backward_utf16,
        insert_newline_continue_markup_command_utf16, insert_newline_continue_markup_utf16,
        markdown_syntax_utf16, markdown_utf16_extension, markdown_utf16_with_config,
    },
    language_data::json_language,
    utf16::{
        CandidateFilterResult, Compartment, EditorSelection, EditorState, Extension, StateConfig,
        StateEffectType, Text, TextInput, TransactionPlan, TransactionSpec,
        language::{INDENT_UNIT, IndentStyle},
        view::keymap::keymap_inputs,
    },
};
use serde_json::{Value, json};

const REPLAY: &str = include_str!("fixtures/markdown_unit_markup.jsonl");

fn selection_json(s: &EditorSelection) -> Value {
    let ranges: Vec<_> = s
        .ranges()
        .iter()
        .map(|r| {
            json!([
                r.anchor(),
                r.head(),
                match r.assoc() {
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                    None => 0,
                },
                r.bidi_level(),
                r.goal_column().map(|col| col as usize),
                r.undirectional()
            ])
        })
        .collect();
    json!({"ranges": ranges, "main": s.main_index()})
}

fn selection(value: &Value) -> EditorSelection {
    let ranges = value["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let (anchor, head, assoc, bidi, goal, undirectional): (
                usize,
                usize,
                i8,
                Option<u8>,
                Option<f64>,
                bool,
            ) = serde_json::from_value(r.clone()).unwrap();
            assert!(!undirectional, "fixtures use directional selections");
            let assoc = match assoc {
                -1 => Some(Assoc::Before),
                1 => Some(Assoc::After),
                _ => None,
            };
            if anchor == head {
                EditorSelection::cursor(head, assoc, bidi, goal)
            } else {
                EditorSelection::range(anchor, head, goal, bidi, assoc)
            }
        })
        .collect();
    EditorSelection::new(ranges, value["main"].as_u64().unwrap() as usize).unwrap()
}

fn list_syntax(node: MarkdownUnitNode<'_>, out: &mut Vec<Value>) {
    use MarkdownNodeKind::{
        Emphasis, FencedCode, ListItem, ListMark, OrderedList, Paragraph, SetextHeading2,
    };
    if matches!(
        node.kind(),
        OrderedList | ListItem | ListMark | Paragraph | Emphasis | FencedCode | SetextHeading2
    ) {
        let range = node.range();
        out.push(json!([
            format!("{:?}", node.kind()),
            range.start,
            range.end
        ]));
    }
    for child in node.children() {
        list_syntax(child, out);
    }
}

fn text(lines: Vec<Vec<u16>>) -> Text {
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn snapshot(state: &EditorState, plan: &TransactionPlan, effect: &StateEffectType<usize>) -> Value {
    let changes: Vec<_> = plan
        .changes
        .iter_changes(true)
        .map(|(old, new, insert)| {
            json!([old.start, old.end, new.start, new.end, insert.to_lines()])
        })
        .collect();
    let effects: Vec<_> = plan.effects.iter().filter_map(|e| e.get(effect)).collect();
    json!({"changes": changes, "lines": plan.new_doc(state).unwrap().to_lines(),
        "selection": selection_json(&plan.new_selection(state).unwrap()),
        "event": plan.annotation(Transaction::user_event_annotation()),
        "scroll": plan.scroll_into_view, "effects": effects})
}

#[test]
fn pinned_unmounted_markup_plans_and_transactions() {
    let mut rows = REPLAY
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let manifest_pins: Vec<_> = ["packages", "referenceDependencies", "runtimeDependencies"]
        .iter()
        .flat_map(|key| manifest[key].as_array().unwrap())
        .collect();
    let pins = rows.next().unwrap();
    for captured in pins["packages"].as_array().unwrap() {
        let pin = manifest_pins
            .iter()
            .find(|pin| captured["name"] == pin["name"])
            .unwrap();
        for field in ["name", "version", "integrity"] {
            assert_eq!(captured[field], pin[field]);
        }
    }
    for required in [
        "@codemirror/lang-markdown",
        "@codemirror/state",
        "@lezer/markdown",
    ] {
        assert!(
            pins["packages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|pin| pin["name"] == required)
        );
    }

    let tight = insert_newline_continue_markup_command_utf16(MarkdownNewlineConfig {
        non_tight_lists: false,
    });
    let mut mismatches = Vec::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let opts = &row["opts"];
        let mut config = StateConfig::new(&[], true).with_read_only(opts["readOnly"] == true);
        if let Some(separator) = opts["separator"].as_str() {
            config = config.with_line_separator(&separator.encode_utf16().collect::<Vec<_>>());
        }
        let seen = Arc::new(Mutex::new(Vec::new()));
        let effect = StateEffectType::<usize>::new();
        if opts["filter"] == true {
            let seen = seen.clone();
            let effect = effect.clone();
            config = config.with_candidate_filter(move |candidate| {
                assert!(candidate.plan().is_user_event("input"));
                assert!(candidate.plan().scroll_into_view);
                seen.lock()
                    .unwrap()
                    .push(snapshot(candidate.start(), candidate.plan(), &effect));
                let mut replacement = candidate.plan().clone();
                replacement.selection = Some(EditorSelection::single(0, 0));
                replacement
                    .effects
                    .push(effect.of(candidate.new_doc()?.line_count()));
                Ok(CandidateFilterResult::Replace(replacement))
            });
        }
        let mut extensions = vec![config.into()];
        if opts["inactive"] != true {
            extensions.push(commonmark_utf16_extension());
        }
        if let Some(indent) = opts["indent"].as_str() {
            extensions.push(INDENT_UNIT.of(IndentStyle::parse(indent).unwrap()));
            extensions.push(
                StateConfig::default()
                    .with_tab_size(8.try_into().unwrap())
                    .into(),
            );
        }
        let source = text(serde_json::from_value(row["lines"].clone()).unwrap());
        let selection = selection(&row["selection"]);
        let state = EditorState::new_with_extensions(
            TextInput::Text(&source),
            selection.clone(),
            Extension::group(extensions),
        )
        .unwrap();
        assert!(keymap_inputs(&state).unwrap().is_empty(), "{name}");
        let initial = markdown_syntax_utf16(&state).unwrap();
        let planned = match row["command"].as_str().unwrap() {
            "enter" => insert_newline_continue_markup_utf16(&state),
            "tight" => tight(&state),
            "delete" => delete_markup_backward_utf16(&state),
            _ => unreachable!(),
        }
        .unwrap_or_else(|err| panic!("{name}: {err:?}"));
        assert!(
            seen.lock().unwrap().is_empty(),
            "planning ran hooks: {name}"
        );
        assert_eq!(state.text(), &source, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        if let Some(initial) = &initial {
            assert!(Arc::ptr_eq(
                initial,
                &markdown_syntax_utf16(&state).unwrap().unwrap()
            ));
        }
        if opts["listSyntax"] == true {
            let mut nodes = Vec::new();
            list_syntax(initial.unwrap().root(), &mut nodes);
            let actual = json!(nodes);
            let expected = &row["listSyntax"];
            if &actual != expected {
                mismatches.push(format!(
                    "{name} syntax\n actual {actual}\n pinned {expected}"
                ));
            }
        }
        let expected_result = &row["result"];
        if opts["readOnly"] == true {
            assert!(row["result"].is_object(), "stock handles {name}");
            assert!(planned.is_none(), "guard: {name}");
            continue;
        }
        let actual = if let Some(plan) = planned {
            let unfiltered = snapshot(&state, &plan, &effect);
            let expected = if opts["filter"] == true {
                &row["proposed"]
            } else {
                expected_result
            };
            if &unfiltered != expected {
                mismatches.push(format!(
                    "{name} unfiltered\n actual {unfiltered}\n pinned {expected}"
                ));
            }
            let candidate = state.prepare_transaction(&[plan.as_spec()]).unwrap();
            let accepted = snapshot(&state, candidate.plan(), &effect);
            let result = candidate.apply().unwrap();
            assert_eq!(
                json!(result.state.text().to_lines()),
                accepted["lines"],
                "{name}"
            );
            assert_eq!(
                selection_json(result.state.selection()),
                accepted["selection"],
                "{name}"
            );
            assert_eq!(
                result.inverse.apply(result.state.text()).unwrap(),
                source,
                "{name}"
            );
            accepted
        } else {
            Value::Null
        };
        if &actual != expected_result {
            mismatches.push(format!(
                "{name} accepted\n actual {actual}\n pinned {expected_result}"
            ));
        }
        let expected_hooks = if row["proposed"].is_null() {
            Vec::new()
        } else {
            vec![row["proposed"].clone()]
        };
        assert_eq!(*seen.lock().unwrap(), expected_hooks, "{name}");
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn stock_markup_bindings_precede_and_fall_through_to_editor_commands() {
    use codemirror_rs::{
        setup::SetupCommand,
        utf16::{
            command_keys::{CommandGeometry, CommandKeyDispatcher},
            setup::minimal_setup,
            view::{
                EditorView,
                keymap::{KeyEvent, KeyPlatform},
            },
        },
    };
    use std::time::Duration;

    let mut checked = 0;
    for row in REPLAY
        .lines()
        .skip(1)
        .map(|row| serde_json::from_str::<Value>(row).unwrap())
    {
        let opts = &row["opts"];
        let Some(key) = opts["key"].as_str() else {
            continue;
        };
        checked += 1;
        let name = &row["name"];
        let disabled = opts["disableKeys"] == true;
        let bundle = if disabled {
            markdown_utf16_with_config(MarkdownConfig {
                add_keymap: false,
                ..Default::default()
            })
        } else {
            markdown_utf16_extension()
        };
        let doc = text(serde_json::from_value(row["lines"].clone()).unwrap());
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            selection(&row["selection"]),
            Extension::group([minimal_setup(), bundle]),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let result = CommandKeyDispatcher::new(KeyPlatform::Linux)
            .dispatch(
                &mut view,
                "editor",
                KeyEvent::new(key, Default::default()),
                Duration::ZERO,
                CommandGeometry::default(),
            )
            .unwrap();
        assert!(result.key.handled, "{name}");
        assert_eq!(
            matches!(result.setup_command, Some(SetupCommand::Markdown(_))),
            !disabled && !row["result"].is_null(),
            "{name}"
        );
        let update = result.update.unwrap();
        let [step] = update.transactions() else {
            panic!("{name}: expected one transaction")
        };
        let tr = step.transaction();
        let actual = json!({
            "lines": tr.state.text().to_lines(),
            "selection": selection_json(tr.state.selection()),
            "event": tr.annotation(Transaction::user_event_annotation()),
            "scroll": tr.scroll_into_view,
        });
        for (key, value) in actual.as_object().unwrap() {
            assert_eq!(value, &row["keyResult"][key], "{name}: {key}");
        }
    }
    assert_eq!(checked, 4);
}

#[test]
fn planners_read_only_the_winning_current_projection() {
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&"- 😀".encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(4, 4),
        Extension::group([
            slot.of(commonmark_utf16_extension()),
            json_language().utf16_extension(),
        ]),
    )
    .unwrap();
    let first = insert_newline_continue_markup_utf16(&state)
        .unwrap()
        .unwrap();
    let next = state
        .prepare_transaction(&[first.as_spec()])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(delete_markup_backward_utf16(&next).unwrap().is_some());
    let switched = next
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(Extension::default())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(markdown_syntax_utf16(&switched).unwrap().is_none());
    assert!(
        insert_newline_continue_markup_utf16(&switched)
            .unwrap()
            .is_none()
    );
    assert!(delete_markup_backward_utf16(&switched).unwrap().is_none());

    let deep = format!("- {}x{}", "*".repeat(96), "*".repeat(96));
    let deep = EditorState::new_with_extensions(
        TextInput::Units(&deep.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(2, 2),
        commonmark_utf16_extension(),
    )
    .unwrap();
    assert!(markdown_syntax_utf16(&deep).unwrap().is_none());
    assert!(
        insert_newline_continue_markup_utf16(&deep)
            .unwrap()
            .is_none()
    );
    assert!(delete_markup_backward_utf16(&deep).unwrap().is_none());
}
