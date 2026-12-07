//! Replay headless Go source queries and snippet picks from the pinned npm packages.

use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    Assoc, LanguageData,
    autocomplete::{
        snippet::utf16::active_snippet,
        utf16::{
            CompletionSource as SharedSource, CompletionSourceSession, CompletionStatus,
            PickedCompletion, completion_sources_at, picked_completion,
        },
    },
    language::go::{
        GoUnitViewport,
        utf16::{CompletionOption, CompletionSource, go_extension},
    },
    language_data::{go_language, json_language},
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Extension, Precedence, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec,
        command_keys::{
            CommandKeyContext, CommandKeyDispatcher, CommandKeyResult, SourceCompletionKeyContext,
        },
        language::{INDENT_UNIT, IndentStyle},
        setup::basic_setup,
        view::{
            EditorView,
            keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        },
    },
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/go_utf16_completion.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn state(lines: &[&[u16]], at: usize, extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(&Text::from_lines(lines).unwrap()),
        EditorSelection::single(at, at),
        Extension::group([
            extensions,
            StateConfig::default().with_line_separator(&[58, 58]).into(),
        ]),
    )
    .unwrap()
}

fn base(extensions: Extension) -> EditorState {
    state(
        &[&"package p".encode_utf16().collect::<Vec<_>>(), &[]],
        10,
        extensions,
    )
}

// The completion fixture calls forceParsing before querying each editor snapshot.
fn publish_go_tree(state: EditorState) -> EditorState {
    GoUnitViewport::default()
        .force(&state, state.text().len(), usize::MAX)
        .unwrap()
        .map_or(state, |tr| tr.state)
}

fn fixture_state(row: &Value, extensions: Extension) -> (EditorState, usize) {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let lines: Vec<_> = lines.iter().map(Vec::as_slice).collect();
    let at = row["at"].as_u64().unwrap() as usize;
    (publish_go_tree(state(&lines, at, extensions)), at)
}

fn sources(state: &EditorState, at: usize) -> Vec<CompletionSource> {
    state
        .language_data_at("autocomplete", at, Assoc::Before)
        .unwrap()
}

fn options(values: &[CompletionOption]) -> Value {
    Value::Array(
        values
            .iter()
            .map(|option| {
                json!([
                    option.label,
                    option.detail,
                    option.kind,
                    option.snippet.is_some()
                ])
            })
            .collect(),
    )
}

fn picked_options(values: &[Arc<PickedCompletion>]) -> Value {
    let string = |units: Option<&[u16]>| units.map(|units| String::from_utf16(units).unwrap());
    Value::Array(
        values
            .iter()
            .map(|option| {
                json!([
                    option.label,
                    string(option.detail.as_deref()),
                    string(option.kind.as_deref()),
                    option.snippet.is_some()
                ])
            })
            .collect(),
    )
}

fn source_names<'a, T: ?Sized>(found: &[Arc<T>], known: &[(&'a str, &Arc<T>)]) -> Vec<&'a str> {
    found
        .iter()
        .map(|callback| {
            known
                .iter()
                .find(|(_, source)| Arc::ptr_eq(callback, source))
                .unwrap()
                .0
        })
        .collect()
}

#[test]
fn installed_sources_keep_the_pinned_order_and_identity() {
    let go = go_language();
    let json_lang = json_language().utf16_extension();
    let full = go_extension();
    let fresh = go_extension();
    let base_state = base(full.clone());
    let known = sources(&base_state, 10);
    let fresh_state = base(fresh.clone());
    let fresh_sources = sources(&fresh_state, 10);
    assert_eq!(known.len(), 2, "stock Go support needs both sources");
    assert_eq!(fresh_sources.len(), 2);
    assert!(!Arc::ptr_eq(&known[0], &fresh_sources[0]));
    assert!(Arc::ptr_eq(&known[1], &fresh_sources[1]));
    let shared = completion_sources_at(&base_state, 10).unwrap();
    let fresh_shared = completion_sources_at(&fresh_state, 10).unwrap();
    assert_eq!(shared.len(), 2);
    assert_eq!(fresh_shared.len(), 2);
    assert!(!Arc::ptr_eq(&shared[0], &fresh_shared[0]));
    assert!(Arc::ptr_eq(&shared[1], &fresh_shared[1]));
    let catalog =
        |callback: &SharedSource| callback(&base_state, 10, true).unwrap().unwrap().options;
    let a = catalog(&shared[0]);
    let b = catalog(&fresh_shared[0]);
    assert!(!Arc::ptr_eq(&a, &b));
    assert!(a.iter().zip(b.iter()).all(|(a, b)| Arc::ptr_eq(a, b)));
    let custom: CompletionSource = Arc::new(|_, _, _| None);
    let shared_custom: SharedSource = Arc::new(|_, _, _| Ok(None));
    let custom_data = Extension::group([
        go.utf16_data(LanguageData::default().with("autocomplete", custom.clone())),
        go.utf16_data(LanguageData::default().with("autocomplete", shared_custom.clone())),
    ]);
    let names = [
        ("fixed", &known[0]),
        ("local", &known[1]),
        ("fresh fixed", &fresh_sources[0]),
        ("custom", &custom),
    ];
    let shared_names = [
        ("fixed", &shared[0]),
        ("local", &shared[1]),
        ("fresh fixed", &fresh_shared[0]),
        ("custom", &shared_custom),
    ];
    for row in rows("routing") {
        let name = row["name"].as_str().unwrap();
        let extension = match name {
            "parser only" => go.utf16_extension(),
            "full" => full.clone(),
            "same extension twice" => Extension::group([full.clone(), full.clone()]),
            "fresh bundles" => Extension::group([full.clone(), fresh.clone()]),
            "precedence" => Extension::group([
                full.clone(),
                custom_data.clone().with_precedence(Precedence::High),
                fresh.clone().with_precedence(Precedence::Low),
            ]),
            "inactive Go" => Extension::group([
                json_lang.clone().with_precedence(Precedence::High),
                full.clone(),
            ]),
            "active Go" => Extension::group([
                json_lang.clone(),
                full.clone().with_precedence(Precedence::High),
            ]),
            "configured Go" => Extension::group([
                go.configure(None, Some("configured")).utf16_extension(),
                full.clone(),
            ]),
            _ => panic!("unknown routing case: {name}"),
        };
        let state = base(extension);
        let actual = source_names(&sources(&state, 10), &names);
        assert_eq!(json!(actual), row["sources"], "{name}");
        let actual = source_names(&completion_sources_at(&state, 10).unwrap(), &shared_names);
        assert_eq!(json!(actual), row["sources"], "{name}");
        assert!(sources(&state, 11).is_empty());
        assert!(completion_sources_at(&state, 11).unwrap().is_empty());
        if name == "inactive Go" {
            assert!(known[0](&state, 10, true).is_some());
            assert!(shared[0](&state, 10, true).unwrap().is_some());
            // The exported local source can be called directly. With no
            // Go scope here, an explicit query returns an empty list.
            let local = known[1](&state, 10, true).unwrap();
            assert_eq!(local.from, 10);
            assert!(local.options.is_empty());
            let local = shared[1](&state, 10, true).unwrap().unwrap();
            assert_eq!(local.from, 10);
            assert!(local.options.is_empty());
        }
    }
}

#[test]
fn queries_keep_exact_utf16_positions_labels_and_validity() {
    let full = go_extension();
    let state = base(full.clone());
    let stock = sources(&state, 10);
    let catalog = stock[0](&state, 10, true).unwrap();
    let shared = completion_sources_at(&state, 10).unwrap();
    let shared_catalog = shared[0](&state, 10, true).unwrap().unwrap();
    let expected = &rows("catalog").next().unwrap()["options"];
    assert_eq!(options(&catalog.options), *expected);
    assert_eq!(picked_options(&shared_catalog.options), *expected);
    for row in rows("query") {
        let (state, at) = fixture_state(&row, full.clone());
        let inputs: Vec<Vec<u16>> = serde_json::from_value(row["validInputs"].clone()).unwrap();
        let legacy = sources(&state, at);
        let shared = completion_sources_at(&state, at).unwrap();
        assert_eq!(legacy.len(), 2);
        assert_eq!(shared.len(), 2);
        for (mode, explicit) in [false, true].into_iter().enumerate() {
            for (index, (legacy, shared)) in legacy.iter().zip(&shared).enumerate() {
                let expected = &row["results"][mode][index];
                let old = legacy(&state, at, explicit);
                let new = shared(&state, at, explicit).unwrap();
                assert_eq!(old.is_none(), expected.is_null(), "{}", row["name"]);
                assert_eq!(
                    new.is_none(),
                    expected.is_null(),
                    "{} (shared)",
                    row["name"]
                );
                let (Some(old), Some(new)) = (old, new) else {
                    continue;
                };
                assert_eq!(old.from, new.from);
                assert!(new.filter);
                let options = if index == 0 {
                    assert!(Arc::ptr_eq(&old.options, &catalog.options));
                    assert!(Arc::ptr_eq(&new.options, &shared_catalog.options));
                    json!("fixed")
                } else {
                    let exact = picked_options(&new.options);
                    assert_eq!(exact, options(&old.options));
                    exact
                };
                let valid = new.valid_for.unwrap();
                let validity: Vec<_> = inputs
                    .iter()
                    .map(|text| valid(text, new.from..at, &state))
                    .collect();
                assert!(
                    inputs
                        .iter()
                        .zip(&validity)
                        .all(|(text, &valid)| valid == old.valid_for(text))
                );
                assert_eq!(
                    json!({"from": new.from, "to": new.to, "options": options, "valid": validity}),
                    *expected,
                    "{}",
                    row["name"]
                );
            }
        }
    }
}

#[test]
fn local_source_reads_the_queried_snapshot_after_an_edit() {
    let row = rows("edit").next().unwrap();
    let (before, at) = fixture_state(&row, go_extension());
    let local = sources(&before, at).remove(1);
    let shared = completion_sources_at(&before, at).unwrap().remove(1);
    let insert: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
    let pos = |key: &str| row[key].as_u64().unwrap() as usize;
    let after = before
        .update_specs(
            &[ChangeSpec {
                range: pos("from")..pos("to"),
                insert: TextInput::Units(&insert),
            }],
            None,
        )
        .unwrap()
        .state;
    let after = publish_go_tree(after);
    for (state, tag) in [(&before, "before"), (&after, "after")] {
        let at = state.selection().main().head();
        assert!(Arc::ptr_eq(&local, &sources(state, at)[1]));
        let result = local(state, at, false).unwrap();
        assert_eq!(json!([at, result.from, options(&result.options)]), row[tag]);
        assert!(Arc::ptr_eq(
            &shared,
            &completion_sources_at(state, at).unwrap()[1]
        ));
        let result = shared(state, at, false).unwrap().unwrap();
        assert_eq!(
            json!([at, result.from, picked_options(&result.options)]),
            row[tag]
        );
    }
}

fn key(
    keys: &mut CommandKeyDispatcher,
    view: &mut EditorView,
    session: &mut CompletionSourceSession,
    key: &str,
    time: u64,
    opened: u64,
) -> CommandKeyResult {
    keys.dispatch_with_completion_sources(
        view,
        "editor",
        KeyEvent::new(
            key,
            KeyModifiers {
                control: key == " ",
                ..Default::default()
            },
        ),
        Duration::from_millis(time),
        CommandKeyContext::default(),
        SourceCompletionKeyContext {
            session,
            opened_at: Duration::from_millis(opened),
            visible_rows: None,
        },
    )
    .unwrap()
}

fn source_session(view: &EditorView) -> CompletionSourceSession {
    CompletionSourceSession::new(view.state(), Default::default(), |a, b| {
        a.label.cmp(b.label)
    })
    .unwrap()
}

#[test]
fn basic_setup_opens_the_go_list_and_picks_all_stock_snippets() {
    let full = Extension::group([
        basic_setup(),
        go_extension(),
        INDENT_UNIT.of(IndentStyle::parse("   ").unwrap()),
    ]);
    let catalog = rows("catalog").next().unwrap();
    for mut row in rows("apply") {
        let index = row["index"].as_u64().unwrap() as usize;
        let label: Vec<u16> = serde_json::from_value(catalog["options"][index][0].clone()).unwrap();
        // The oracle uses "fu" for every pick. Use a matching two-unit prefix
        // for the actual ranked list without changing the replaced range.
        row["lines"][2] = json!([32, 32, label[0], label[1]]);
        let (state, at) = fixture_state(&row, full.clone());
        let legacy = sources(&state, at)[0](&state, at, false).unwrap();
        let option = &legacy.options[index];
        let mut view = EditorView::new(state);
        let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
        let mut session = source_session(&view);
        let start = key(&mut keys, &mut view, &mut session, " ", 0, 0);
        assert!(start.key.handled && start.update.is_none() && start.host_action.is_none());
        assert_eq!(session.status(), CompletionStatus::Pending);
        let opens = Duration::from_millis(50);
        assert_eq!(session.deadline(), Some(opens));
        assert!(session.poll(opens).unwrap());
        assert_eq!(session.status(), CompletionStatus::Active);
        let ready = session.ready().unwrap();
        let detail = option.detail.map(|text| text.encode_utf16().collect());
        let selected = ready
            .rows()
            .iter()
            .position(|row| row.item.label == label && row.item.detail == detail)
            .unwrap();
        if index < 2 {
            assert_eq!(
                selected, index,
                "the two func variants keep their source order"
            );
        }
        let item = ready.rows()[selected].item.clone();
        let fixed = &completion_sources_at(view.state(), at).unwrap()[0];
        let catalog = fixed(view.state(), at, false).unwrap().unwrap();
        assert!(Arc::ptr_eq(&item, &catalog.options[index]));
        assert_eq!(ready.rows()[selected].range, at - 2..at);
        assert_eq!(
            item.snippet.as_deref(),
            Some(&option.snippet.unwrap().snippet())
        );
        for _ in 0..selected {
            assert!(
                key(&mut keys, &mut view, &mut session, "ArrowDown", 125, 50)
                    .key
                    .handled
            );
        }
        let accepted = key(&mut keys, &mut view, &mut session, "Enter", 126, 50)
            .update
            .unwrap();
        let tr = accepted.transactions()[0].transaction();
        assert!(tr.is_user_event("input.complete"));
        assert!(std::ptr::eq(
            tr.annotation(picked_completion()).unwrap(),
            item.as_ref()
        ));
        for step in accepted.transactions() {
            session.update(step, Duration::from_millis(126)).unwrap();
        }
        assert_eq!(session.status(), CompletionStatus::Inactive);
        assert_eq!(
            json!(view.state().text().to_lines()),
            row["after"],
            "snippet {index}"
        );
        let selections = row["selections"].as_array().unwrap();
        for (i, expected) in selections.iter().enumerate() {
            let actual: Vec<_> = view
                .state()
                .selection()
                .ranges()
                .iter()
                .map(|r| [r.anchor(), r.head()])
                .collect();
            assert_eq!(json!(actual), *expected, "snippet {index}, field {i}");
            if i + 1 < selections.len() {
                assert_eq!(
                    active_snippet(view.state())
                        .unwrap()
                        .unwrap()
                        .active_field(),
                    i
                );
                let tab = keys
                    .dispatch_with_context(
                        &mut view,
                        "editor",
                        KeyEvent::new("Tab", Default::default()),
                        Duration::from_millis(127 + i as u64),
                        CommandKeyContext::default(),
                    )
                    .unwrap();
                assert!(tab.key.handled && tab.update.is_some());
            }
        }
        assert!(active_snippet(view.state()).unwrap().is_none());
    }
}

#[test]
fn basic_setup_implicitly_opens_and_picks_a_go_local_name() {
    let name: Vec<_> = "é🦀".encode_utf16().collect();
    let lines = ["package p", "var é🦀 = 1", "func f() { _ =  }"];
    let lines = lines.map(|line| line.encode_utf16().collect::<Vec<_>>());
    let at = lines[0].len() + lines[1].len() + "func f() { _ = ".len() + 2;
    let state = state(
        &lines.each_ref().map(Vec::as_slice),
        at,
        Extension::group([basic_setup(), go_extension()]),
    );
    let mut view = EditorView::new(state);
    let mut session = source_session(&view);
    let update = view
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range: at..at,
                insert: TextInput::Units(&name[..1]),
            }])),
            selection: Some(&EditorSelection::single(at + 1, at + 1)),
            user_event: Some("input.type"),
            ..Default::default()
        }])
        .unwrap();
    for step in update.transactions() {
        session.update(step, Duration::ZERO).unwrap();
    }
    assert_eq!(session.status(), CompletionStatus::Pending);
    assert!(session.poll(Duration::from_millis(100)).unwrap());
    let row = &session.ready().unwrap().rows()[0];
    assert_eq!(row.item.label, name);
    let local = &completion_sources_at(view.state(), at + 1).unwrap()[1];
    let result = local(view.state(), at + 1, false).unwrap().unwrap();
    assert!(result.options.iter().any(|o| Arc::ptr_eq(o, &row.item)));
    assert_eq!(row.range, at..at + 1);
    assert!(row.item.snippet.is_none());
    let item = row.item.clone();
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let accepted = key(&mut keys, &mut view, &mut session, "Enter", 175, 100)
        .update
        .unwrap();
    assert_eq!(view.state().slice_doc(at..at + name.len()).unwrap(), name);
    assert!(std::ptr::eq(
        accepted.transactions()[0]
            .transaction()
            .annotation(picked_completion())
            .unwrap(),
        item.as_ref()
    ));
    assert!(active_snippet(view.state()).unwrap().is_none());
}
