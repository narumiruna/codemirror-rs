use std::{
    future::Future,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    Text, Transaction,
    commands::Indentation,
    language::{IndentOptions, fold::foldable_in_state, get_indentation, sass::SassDialect},
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, NativeLanguage, NativeSyntax,
        StylesheetCompletionSource, attached_language_snapshot,
    },
    setup::basic_setup,
    view::keymap::KeyPlatform,
};
use serde_json::{Value, json};

fn rows(language: NativeLanguage) -> impl Iterator<Item = Value> {
    let fixture = match language {
        NativeLanguage::Css => include_str!("../fixtures/css_editor_line_policy.jsonl"),
        NativeLanguage::Less => include_str!("../fixtures/less_editor_line_policy.jsonl"),
        NativeLanguage::Sass(_) => include_str!("../fixtures/sass_editor_line_policy.jsonl"),
        _ => unreachable!(),
    };
    fixture
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| match language {
            NativeLanguage::Sass(dialect) => row["indented"] == (dialect == SassDialect::Indented),
            _ => true,
        })
}

fn services(language: NativeLanguage) -> impl Iterator<Item = Value> {
    rows(language).filter(|row| row["head"].is_null())
}

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn policy(row: &Value) -> Extension {
    row["separator"]
        .as_str()
        .map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()))
}

fn bundle(language: NativeLanguage) -> Extension {
    static LOAD: Mutex<()> = Mutex::new(());
    let _guard = LOAD.lock().unwrap();
    let name = match language {
        NativeLanguage::Css => "CSS",
        NativeLanguage::Less => "LESS",
        NativeLanguage::Sass(SassDialect::Scss) => "SCSS",
        NativeLanguage::Sass(SassDialect::Indented) => "Sass",
        _ => unreachable!(),
    };
    let entry = LanguageDescription::match_name(LANGUAGES, name, false).unwrap();
    let load = entry.catalog_support_load().unwrap();
    let Poll::Ready(Ok(support)) = pin!(load.load()).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("expected the stock {name} bundle");
    };
    support.extension().unwrap()
}

fn node_rows(syntax: &NativeSyntax) -> Vec<Value> {
    macro_rules! rows {
        ($doc:ident, $name:expr) => {
            $doc.nodes()
                .map(|node| {
                    let depth =
                        std::iter::successors(node.parent(), |parent| parent.parent()).count();
                    let range = node.range();
                    json!([$name(node), range.start, range.end, depth])
                })
                .collect()
        };
    }
    match syntax {
        NativeSyntax::Css(doc) => {
            rows!(doc, |node: codemirror_rs::language::css::CssNode<'_>| node
                .kind()
                .name())
        }
        NativeSyntax::Less(doc) => rows!(doc, |node: codemirror_rs::language::less::LessNode<
            '_,
        >| node.kind().name()),
        NativeSyntax::Sass(doc) => rows!(doc, codemirror_rs::language::sass::SassNode::name),
        _ => unreachable!(),
    }
}

fn check(state: &EditorState, expected: &Value, phase: &str) {
    let active = attached_language_snapshot(state).unwrap();
    assert_eq!(active.text(), state.text(), "{phase}: original bytes");
    assert_eq!(
        json!(node_rows(active.syntax())),
        expected["nodes"],
        "{phase}: tree"
    );
    for line in expected["lines"].as_array().unwrap() {
        let from = offset(&line[0]);
        let to = offset(&line[1]);
        let actual = json!([
            from,
            to,
            get_indentation(state, from, IndentOptions::default(), None).unwrap(),
            foldable_in_state(state, from, to).map(|range| [range.start, range.end])
        ]);
        assert_eq!(actual, *line, "{phase}: line at {from}");
    }
    let at = offset(&expected["completion"][0]);
    let sources =
        state.language_data_at::<StylesheetCompletionSource>("autocomplete", at, Assoc::Before);
    let [source] = sources.as_slice() else {
        panic!("expected one stylesheet completion source");
    };
    let result = source(state, at, false).unwrap();
    let options: Vec<_> = result.options.iter().map(|o| (&o.label, &o.kind)).collect();
    assert_eq!(
        json!([at, result.from, options]),
        expected["completion"],
        "{phase}: variables"
    );
}

pub fn check_services(language: NativeLanguage) {
    let bundle = bundle(language);
    for row in services(language) {
        let source = row["source"].as_str().unwrap();
        let label = format!("{} {}", row["name"], row["separator"]);
        assert_eq!(
            json!(node_rows(&language.parse(Text::new(source)).unwrap())),
            row["raw"],
            "{label}: raw parser"
        );
        let mut state =
            EditorState::with_extensions(source, Extension::group([bundle.clone(), policy(&row)]))
                .unwrap();
        let retained = state.clone();
        check(&state, &row["before"], &label);
        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            offset(&edit[0])..offset(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        state.update(Transaction::new(changes)).unwrap();
        assert_eq!(state.text().as_str(), row["edited"]);
        check(&state, &row["after"], &label);
        assert_eq!(retained.text().as_str(), source);
        check(&retained, &row["before"], &label);
    }
}

pub fn check_reconfigure(language: NativeLanguage) {
    let mut rows = services(language);
    let implicit = rows.next().unwrap();
    let explicit = rows.next().unwrap();
    let source = implicit["source"].as_str().unwrap();
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        source,
        Extension::group([bundle(language), slot.of(policy(&implicit))]),
    )
    .unwrap();
    let retained = state.clone();
    let before = attached_language_snapshot(&state).unwrap();
    state
        .update(Transaction::default().with_effects([slot.reconfigure(policy(&explicit))]))
        .unwrap();
    let after = attached_language_snapshot(&state).unwrap();
    assert!(!Arc::ptr_eq(&before, &after));
    check(&state, &explicit["before"], "reconfigured");
    check(&retained, &implicit["before"], "retained");
    state
        .update(
            Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of("||".into()))]),
        )
        .unwrap();
    assert!(Arc::ptr_eq(
        &after,
        &attached_language_snapshot(&state).unwrap()
    ));
    assert_eq!(state.text().as_str(), source);
}

fn input_rows(language: NativeLanguage) -> impl Iterator<Item = (Value, EditorState)> {
    let bundle = bundle(language);
    rows(language)
        .filter(|row| !row["head"].is_null())
        .map(move |row| {
            let head = offset(&row["head"]);
            let state = EditorState::create_from_text(
                Text::new(row["source"].as_str().unwrap()),
                Some(EditorSelection::single(head, head)),
                Extension::group([bundle.clone(), policy(&row)]),
            )
            .unwrap();
            (row, state)
        })
}

fn input(state: &EditorState, row: &Value) -> Transaction {
    state
        .replace_selection("}")
        .unwrap()
        .with_user_event(row["event"].as_str().unwrap())
}

fn check_input(state: &EditorState, row: &Value) {
    assert_eq!(
        state.text().as_str(),
        row["result"],
        "{} {}",
        row["name"],
        row["separator"]
    );
    assert_eq!(state.selection().main().head(), offset(&row["caret"]));
}

pub fn check_setup_input(language: NativeLanguage) {
    for (row, state) in input_rows(language) {
        let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
        let proposed = input(setup.view().state(), &row);
        setup
            .view_mut()
            .update(proposed, (), |_| (None, ()))
            .unwrap();
        check_input(setup.view().state(), &row);
        assert_eq!(setup.view().undo_depth(), 1);
        setup.view_mut().undo().unwrap();
        assert_eq!(setup.view().state().text().as_str(), row["source"]);
    }
}

pub fn check_direct_input(language: NativeLanguage) {
    for (row, mut state) in input_rows(language) {
        let proposed = language
            .support()
            .reindent_input(&state, input(&state, &row), Indentation::for_state(&state))
            .unwrap();
        state.update(proposed).unwrap();
        check_input(&state, &row);
    }
}
