use codemirror_rs::{
    Assoc,
    autocomplete::utf16::completion_sources_at,
    language::{
        go::utf16::{completion_support, local_completion_source},
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser, markdown_syntax_utf16,
            markdown_utf16_with_code_languages,
        },
    },
    language_data::go_language,
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Extension, TextInput,
        language::{IndentContext, foldable, get_indentation, match_brackets},
    },
};
use serde_json::{Value, json};
use std::{ops::Range, sync::Arc};

fn span(r: Range<usize>) -> [usize; 2] {
    [r.start, r.end]
}

fn verify(state: &EditorState, row: &Value) {
    let md = markdown_syntax_utf16(state).unwrap().unwrap();
    let [overlay] = md.code_overlays() else {
        panic!("expected one Go overlay")
    };
    let mut rows = vec![];
    let mut stack = vec![overlay.root_in_source()];
    while let Some(n) = stack.pop() {
        rows.push([n.term() as usize, n.range().start, n.range().end]);
        stack.extend(n.children().rev());
    }
    assert_eq!(json!(rows), row["rows"], "mounted tree");
    let regions = go_language().find_regions_utf16(state).unwrap();
    assert_eq!(
        json!(regions.into_iter().map(span).collect::<Vec<_>>()),
        row["regions"]
    );
    let text = state.text();
    let context = IndentContext::new(state, Default::default()).unwrap();
    for (pos, want) in row["columns"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            json!(get_indentation(&context, pos).unwrap()),
            *want,
            "indent {pos}"
        );
    }
    for (i, want) in row["folds"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            json!(foldable(state, text.line(i + 1).unwrap().range).map(span)),
            *want,
            "fold line {}",
            i + 1
        );
    }
    for probe in row["brackets"].as_array().unwrap() {
        let at = probe[0].as_u64().unwrap() as usize;
        let dir = if probe[1] == 1 {
            Assoc::After
        } else {
            Assoc::Before
        };
        let hit = match_brackets(state, at, dir, Default::default())
            .unwrap()
            .map(|h| json!([span(h.start), h.end.map(span), h.matched]));
        assert_eq!(json!(hit), probe[2], "bracket {at} {dir:?}");
    }
    for probe in row["completions"].as_array().unwrap() {
        let at = probe[0].as_u64().unwrap() as usize;
        let sources = completion_sources_at(state, at).unwrap();
        let local = sources
            .iter()
            .find(|s| Arc::ptr_eq(s, local_completion_source()));
        assert_eq!(
            local.is_some(),
            probe[1].as_bool().unwrap(),
            "source routing {at}"
        );
        let hit = local.and_then(|s| s(state, at, true).unwrap()).map(|r| {
            json!([
                r.from,
                r.options
                    .iter()
                    .map(|o| String::from_utf16(&o.label).unwrap())
                    .collect::<Vec<_>>()
            ])
        });
        assert_eq!(json!(hit), probe[2], "scope {at}");
    }
}

fn markdown() -> Extension {
    markdown_utf16_with_code_languages(
        MarkdownConfig::default(),
        MarkdownUnitCodeConfig {
            code_languages: Arc::new([(
                "go".encode_utf16().collect(),
                MarkdownUnitCodeParser::Go(go_language().clone()),
            )]),
            default_code_language: None,
        },
    )
}

#[test]
fn quoted_go_routes_recovered_and_repaired_services_in_host_coordinates() {
    let case: Value =
        serde_json::from_str(include_str!("fixtures/go_quoted_recovery.json")).unwrap();
    let doc: Vec<_> = case["doc"].as_str().unwrap().encode_utf16().collect();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        Extension::group([markdown(), completion_support()]),
    )
    .unwrap();
    let at = case["at"].as_u64().unwrap() as usize;
    verify(&state, &case["before"]);
    let after = state
        .update_specs(
            &[ChangeSpec {
                range: at..at,
                insert: TextInput::Units(&"field".encode_utf16().collect::<Vec<_>>()),
            }],
            None,
        )
        .unwrap()
        .state;
    verify(&after, &case["after"]);
    verify(&state, &case["before"]);
}

#[test]
fn installed_basic_setup_picks_local_in_a_quoted_recovering_mount() {
    use codemirror_rs::{
        autocomplete::utf16::{
            ViewCompletions, autocompletion_with, compare_completions, picked_completion,
        },
        utf16::{
            Text,
            command_keys::CommandKeyDispatcher,
            setup::basic_setup,
            view::{
                EditorView,
                keymap::{KeyEvent, KeyPlatform},
            },
        },
    };
    use std::{
        sync::atomic::{AtomicU64, Ordering::Relaxed},
        time::Duration,
    };
    let case: Value =
        serde_json::from_str(include_str!("fixtures/go_quoted_recovery.json")).unwrap();
    let original = case["doc"].as_str().unwrap();
    let doc = original.replace("    local)", "    loc)");
    let pos = doc[..doc.find("loc)").unwrap() + 3].encode_utf16().count();
    let now = Arc::new(AtomicU64::default());
    let clock = now.clone();
    let ext = Extension::group([
        markdown(),
        completion_support(),
        autocompletion_with(
            Default::default(),
            move || Duration::from_millis(clock.load(Relaxed)),
            compare_completions,
        ),
        basic_setup(),
    ]);
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(pos, pos),
        ext,
    )
    .unwrap();
    let mut view = EditorView::new(state);
    view.apply_input(
        pos..pos,
        &Text::from_lines(&[&[u16::from(b'a')]]).unwrap(),
        None,
    )
    .unwrap();
    for _ in 0..4 {
        let driver = ViewCompletions::get(&view).unwrap();
        let Some(delay) = driver.next_wake() else {
            break;
        };
        now.fetch_add(delay.as_millis() as u64, Relaxed);
        ViewCompletions::poll(&mut view).unwrap();
    }
    let ready = ViewCompletions::get(&view)
        .unwrap()
        .session
        .ready()
        .unwrap();
    let row = &ready.rows()[ready.selected_index().unwrap()];
    assert_eq!(String::from_utf16(&row.item.label).unwrap(), "local");
    assert_eq!(row.range, pos - 3..pos + 1);
    now.fetch_add(300, Relaxed);
    let result = CommandKeyDispatcher::new(KeyPlatform::Linux)
        .dispatch(
            &mut view,
            "editor",
            KeyEvent::new("Enter", Default::default()),
            Duration::from_millis(now.load(Relaxed)),
            Default::default(),
        )
        .unwrap();
    let update = result.update.unwrap();
    let pick = update.transactions()[0]
        .transaction()
        .annotation(picked_completion())
        .unwrap();
    assert_eq!(String::from_utf16(&pick.label).unwrap(), "local");
    assert_eq!(
        String::from_utf16(&view.state().text().to_units()).unwrap(),
        original
    );
}
