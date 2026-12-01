use std::{
    future::{Future, ready},
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Waker},
    time::Duration,
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, Compartment, EditorSelection, EditorState,
    Extension, Text, Transaction,
    language::{
        java::JavaTop,
        javascript::JavascriptOptions,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeLoad, MarkdownCodeParser, MarkdownCodeSelection,
            MarkdownDocument, MarkdownParserConfig, markdown_with_parser, plan_markdown_refresh,
            select_markdown_parent_syntax,
        },
        sass::SassDialect,
        sql::SqlDialect,
    },
    language_data::{
        LANGUAGES, LanguageDescription, NativeLanguage, NativeSyntax, cpp_language, go_language,
        java_language, json_language, lezer_language, rust_language, wast_language, xml_language,
        yaml_language,
    },
    legacy_modes::LegacyMode,
    setup::basic_setup,
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform},
};
use serde_json::{Value, json};

fn syntax() -> Extension {
    syntax_with_parsers(true)
}

fn syntax_with_parsers(configured: bool) -> Extension {
    markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |name| match name {
                    "json" => Some(MarkdownCodeParser::Json(json_language().clone())),
                    "wast" if configured => Some(MarkdownCodeParser::Wast(wast_language().clone())),
                    "wast" => Some(MarkdownCodeParser::Native(NativeLanguage::Wast)),
                    "cpp" if configured => Some(MarkdownCodeParser::Cpp(cpp_language().clone())),
                    "go" if configured => Some(MarkdownCodeParser::Go(go_language().clone())),
                    "java-members" => Some(MarkdownCodeParser::Java(java_language().configure(
                        Some(JavaTop::ClassContent),
                        Some(true),
                        None,
                    ))),
                    "java" if configured => Some(MarkdownCodeParser::Java(java_language().clone())),
                    "lezer" if configured => {
                        Some(MarkdownCodeParser::Lezer(lezer_language().clone()))
                    }
                    "rust" if configured => Some(MarkdownCodeParser::Rust(rust_language().clone())),
                    "xml" if configured => Some(MarkdownCodeParser::Xml(xml_language().clone())),
                    "yaml" if configured => Some(MarkdownCodeParser::Yaml(yaml_language().clone())),
                    "cpp" => Some(MarkdownCodeParser::Native(NativeLanguage::Cpp)),
                    "go" => Some(MarkdownCodeParser::Native(NativeLanguage::Go)),
                    "java" => Some(MarkdownCodeParser::Native(NativeLanguage::Java)),
                    "lezer" => Some(MarkdownCodeParser::Native(NativeLanguage::LezerGrammar)),
                    "rust" => Some(MarkdownCodeParser::Native(NativeLanguage::Rust)),
                    "xml" => Some(MarkdownCodeParser::Native(NativeLanguage::Xml)),
                    "yaml" => Some(MarkdownCodeParser::Native(NativeLanguage::Yaml)),
                    "css" => Some(MarkdownCodeParser::Native(NativeLanguage::Css)),
                    "less" => Some(MarkdownCodeParser::Native(NativeLanguage::Less)),
                    "scss" => Some(MarkdownCodeParser::Native(NativeLanguage::Sass(
                        SassDialect::Scss,
                    ))),
                    "sass" => Some(MarkdownCodeParser::Native(NativeLanguage::Sass(
                        SassDialect::Indented,
                    ))),
                    "js" | "ts" | "jsx" | "tsx" => Some(MarkdownCodeParser::Native(
                        NativeLanguage::Javascript(JavascriptOptions {
                            typescript: matches!(name, "ts" | "tsx"),
                            jsx: matches!(name, "jsx" | "tsx"),
                        }),
                    )),
                    "python" => Some(MarkdownCodeParser::Native(NativeLanguage::Python)),
                    "sql" => Some(MarkdownCodeParser::Native(NativeLanguage::Sql(
                        SqlDialect::StandardSql,
                    ))),
                    "html" => Some(MarkdownCodeParser::Native(NativeLanguage::Html)),
                    "php" => Some(MarkdownCodeParser::Native(NativeLanguage::Php)),
                    "jinja" => Some(MarkdownCodeParser::Native(NativeLanguage::Jinja)),
                    "liquid" => Some(MarkdownCodeParser::Native(NativeLanguage::Liquid)),
                    "angular" => Some(MarkdownCodeParser::Native(NativeLanguage::Angular)),
                    "vue" => Some(MarkdownCodeParser::Native(NativeLanguage::Vue)),
                    "shell" => Some(MarkdownCodeParser::Native(NativeLanguage::Legacy(
                        LegacyMode::Shell,
                    ))),
                    "diff" => Some(MarkdownCodeParser::Native(NativeLanguage::Legacy(
                        LegacyMode::Diff,
                    ))),
                    _ => None,
                }),
                fallback: None,
            }),
            ..Default::default()
        },
    )
}

fn snapshot(state: &EditorState) -> Value {
    let sel = state.selection();
    let ranges: Vec<_> = sel
        .ranges()
        .iter()
        .map(|r| json!([r.anchor(), r.head(), r.undirectional()]))
        .collect();
    json!({"main": sel.main_index(), "ranges": ranges})
}

#[test]
fn mod_i_expands_through_json_wast_and_their_markdown_fences() {
    for line in include_str!("fixtures/markdown_parent_syntax.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        check_parent_steps(&row, true);
        if row["source"].as_str().unwrap().contains("```wast") {
            check_parent_steps(&row, false);
        }
    }
}

#[test]
fn mod_i_expands_through_mounted_trees_and_markdown() {
    for line in include_str!("fixtures/markdown_lr_parent_syntax.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        for configured in [false, true] {
            check_parent_steps(&row, configured);
        }
    }
}

fn check_parent_steps(row: &Value, configured: bool) {
    let name = row["name"].as_str().unwrap();
    let ranges = row["start"]["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let [a, b] = [0, 1].map(|i| usize::try_from(r[i].as_u64().unwrap()).unwrap());
            EditorSelection::single(a, b).main()
        })
        .collect();
    let main = usize::try_from(row["start"]["main"].as_u64().unwrap()).unwrap();
    let source = row["source"].as_str().unwrap();
    let state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::new(ranges, main).unwrap()),
        Extension::group([
            syntax_with_parsers(configured),
            ALLOW_MULTIPLE_SELECTIONS.of(true),
        ]),
    )
    .unwrap();
    let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
    assert_eq!(snapshot(setup.view().state()), row["start"], "{name}");
    let event = KeyEvent::new(
        "i",
        KeyModifiers {
            control: true,
            ..Default::default()
        },
    );
    for (step, want) in row["steps"].as_array().unwrap().iter().enumerate() {
        let before = setup.view().state().selection().clone();
        setup
            .key_event_with(
                event,
                Duration::from_millis(u64::try_from(step).unwrap()),
                (),
                Default::default(),
            )
            .unwrap();
        let mut current = snapshot(setup.view().state());
        current["done"] = json!(&before != setup.view().state().selection());
        assert_eq!(setup.view().state().text().as_str(), source);
        assert_eq!(setup.view().undo_depth(), 0);
        if row["cold"]["step"].as_u64() == Some(u64::try_from(step).unwrap()) {
            // The native immutable path matches the pin's cold lookup. The
            // pinned warm PHP query can still expand through the Markdown host.
            assert_ne!(row["cold"]["result"], *want, "{name}: cache dependence");
            assert_eq!(current, row["cold"]["result"], "{name}: cold lookup");
            break;
        }
        assert_eq!(current, *want, "{name} step {step}");
    }
}

#[test]
fn deferred_lr_parent_selection_uses_published_syntax_and_current_byte_offsets() {
    let description = LanguageDescription::match_filename(LANGUAGES, "example.rs").unwrap();
    let load = Arc::new(MarkdownCodeLoad::new(description, |_| {
        ready(Ok(NativeLanguage::Rust.support()))
    }));
    let named = Arc::clone(&load);
    let extension = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Deferred {
                resolve: Arc::new(move |info| {
                    (info == "rust").then(|| MarkdownCodeSelection::Load(Arc::clone(&named)))
                }),
                fallback: None,
            }),
            ..Default::default()
        },
    );
    let raw = "Header\r\n\r\n> ```rust\r\n> fn f() { let x = \"💡猫\"; }\r\n> ```";
    let from = raw.find('"').unwrap();
    let to = raw.rfind('"').unwrap() + 1;
    let at = raw.find('猫').unwrap();
    let mut state = EditorState::create_from_text(
        Text::new(raw),
        Some(EditorSelection::single(at, at)),
        extension,
    )
    .unwrap();
    let pending = state.clone();
    let selection = |state: &EditorState| {
        select_markdown_parent_syntax(state, None)
            .unwrap()
            .unwrap()
            .selection()
            .unwrap()
            .main()
            .range()
    };
    let pending_range = selection(&pending);
    assert_ne!(pending_range, from..to);
    assert!(matches!(
        pin!(load.pending_load().unwrap()).poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(_))
    ));
    assert_eq!(selection(&state), pending_range);
    state
        .update(plan_markdown_refresh(&state).unwrap().unwrap())
        .unwrap();
    assert_eq!(selection(&state), from..to);
    let published = state.clone();
    let insert = "λ";
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(0..0, insert)).unwrap(),
        ))
        .unwrap();
    assert_eq!(selection(&state), from + insert.len()..to + insert.len());
    assert_eq!(selection(&published), from..to);
    assert_eq!(selection(&pending), pending_range);
}

#[test]
fn a_vue_expression_edit_preserves_the_previous_template_selection_path() {
    let source = "> ```vue\r\n> <p :title=\"user.name\">Text</p>\r\n> ```";
    let from = source.find("name").unwrap();
    let before = EditorSelection::single(from + 2, from + 2);
    let mut state =
        EditorState::create_from_text(Text::new(source), Some(before), syntax()).unwrap();
    let retained = state.clone();
    let current = "表示名";
    state
        .update(
            Transaction::new(ChangeSet::single(Change::new(from..from + 4, current)).unwrap())
                .with_selection(EditorSelection::single(
                    from + '表'.len_utf8(),
                    from + '表'.len_utf8(),
                )),
        )
        .unwrap();
    let parent = |state: &EditorState| {
        select_markdown_parent_syntax(state, None)
            .unwrap()
            .unwrap()
            .selection()
            .unwrap()
            .main()
            .range()
    };
    assert_eq!(parent(&state), from..from + current.len());
    assert_eq!(parent(&retained), from..from + 4);
    assert_eq!(state.text().as_str(), source.replace("name", current));
    assert_eq!(retained.text().as_str(), source);
}

#[test]
fn retained_markdown_syntax_survives_detach_without_leaking_into_the_new_state() {
    let source = "```json\r\n{\"x\": 42}\r\n```";
    let at = source.find('2').unwrap();
    let scope = Compartment::new();
    let mut state = EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(at, at)),
        scope.of(syntax()),
    )
    .unwrap();
    let retained = state.clone();
    let span = (at - 1)..(at + 1);
    let selection = select_markdown_parent_syntax(&state, None)
        .unwrap()
        .unwrap();
    assert_eq!(selection.selection().unwrap().main().range(), span);
    state
        .update(Transaction::default().with_effects([scope.reconfigure(Extension::default())]))
        .unwrap();
    assert!(
        select_markdown_parent_syntax(&state, None)
            .unwrap()
            .is_none()
    );
    assert!(
        select_markdown_parent_syntax(&retained, None)
            .unwrap()
            .is_some()
    );
}

#[test]
fn supplied_stale_syntax_never_replaces_the_current_snapshot() {
    let state = EditorState::create_from_text(
        Text::new("*word*"),
        Some(EditorSelection::single(2, 2)),
        syntax(),
    )
    .unwrap();
    let stale = NativeSyntax::Markdown(MarkdownDocument::parse(Text::new("_word_")));
    assert!(
        select_markdown_parent_syntax(&state, Some(&stale))
            .unwrap()
            .is_none()
    );
    assert!(
        select_markdown_parent_syntax(&state, None)
            .unwrap()
            .is_some()
    );
}

#[test]
fn rejects_a_caret_between_cr_and_lf() {
    for source in [
        "```json\r\n{\"x\": 42}\r\n```",
        "> ```html\r\n> <script>\r\n> const x = 12;\r\n> </script>\r\n> ```",
    ] {
        let at = source.match_indices('\r').nth(1).unwrap().0 + 1;
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(at, at)),
            syntax(),
        )
        .unwrap();
        assert!(
            select_markdown_parent_syntax(&state, None)
                .unwrap()
                .is_none()
        );
    }
}
