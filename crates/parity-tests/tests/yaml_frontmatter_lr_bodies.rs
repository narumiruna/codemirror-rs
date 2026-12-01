use std::sync::Arc;

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, ConfigurationError, EditError, EditorSelection,
    EditorState, Extension, Transaction,
    language::{
        IndentOptions, LanguageData,
        brackets::{bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
        lezer::{
            CLOSED_BY, FOLD, INDENT, LANGUAGE_DATA, LanguageFacet, LrFoldCallback, LrIndentStrategy,
        },
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::{
        JavaTop, NativeSyntax, cpp_language, go_language, java_language, rust_language,
        yaml_language,
    },
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn wrapper(mode: &str, alternate: bool) -> (YamlFrontmatterLanguage, Extension) {
    let alternate_data =
        LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
    let block = if mode == "cpp" {
        "CompoundStatement"
    } else {
        "Block"
    };
    let fold: LrFoldCallback = Arc::new(|node, state| {
        let range = node.range();
        assert_eq!(state.text().slice(range.start..range.start + 1), Some("{"));
        Some(range)
    });
    let indent: LrIndentStrategy = Arc::new(|cx| {
        let range = cx.node().range();
        assert_eq!(
            cx.state()?.text().slice(range.start..range.start + 1),
            Some("{")
        );
        Some(cx.base_indent()? + 7)
    });
    let props = [
        FOLD.add(move |node| node.is(block).then(|| Some(fold.clone()))),
        INDENT.add(move |node| node.is(block).then(|| Some(indent.clone()))),
        CLOSED_BY.add(|node| node.is("{").then(|| vec!["]".into()])),
        LANGUAGE_DATA
            .add(move |node| (alternate && node.is_top()).then(|| Some(alternate_data.clone()))),
    ];
    let body_data = LanguageData::default().with(
        "probe",
        match mode {
            "cpp" => "cpp",
            "go" => "go",
            "java" => "java",
            "rust" => "rust",
            _ => unreachable!(),
        },
    );
    match mode {
        "cpp" => (
            YamlFrontmatterLanguage::with_cpp(
                cpp_language()
                    .with_node_props(&props)
                    .configure(Some(true), None),
            ),
            cpp_language().data(body_data),
        ),
        "go" => (
            YamlFrontmatterLanguage::with_go(
                go_language()
                    .with_node_props(&props)
                    .configure(Some(true), None),
            ),
            go_language().data(body_data),
        ),
        "java" => (
            YamlFrontmatterLanguage::with_java(java_language().with_node_props(&props).configure(
                Some(JavaTop::ClassContent),
                Some(true),
                None,
            )),
            java_language().data(body_data),
        ),
        "rust" => (
            YamlFrontmatterLanguage::with_rust(
                rust_language()
                    .with_node_props(&props)
                    .configure(Some(true), None),
            ),
            rust_language().data(body_data),
        ),
        _ => panic!("unknown body {mode}"),
    }
}

fn inspect(state: &EditorState, doc: &YamlFrontmatterDocument, row: &Value, mode: &str) {
    let label = row["label"].as_str().unwrap();
    assert_eq!(state.text().as_str(), row["raw"], "{mode} {label}");
    let body = doc.body_range();
    assert_eq!(json!([body.start, body.end]), row["body"], "{mode} {label}");
    let root = match doc.body() {
        NativeSyntax::Cpp(doc) => doc.root().kind().name(),
        NativeSyntax::Go(doc) => doc.root().kind().name(),
        NativeSyntax::Java(doc) => doc.root().name(),
        NativeSyntax::Rust(doc) => doc.root().kind().name(),
        _ => panic!("not LR body"),
    };
    assert_eq!(root, row["root"], "{mode} {label}");
    let regions = match mode {
        "cpp" => cpp_language().find_regions(state),
        "go" => go_language().find_regions(state),
        "java" => java_language().find_regions(state),
        "rust" => rust_language().find_regions(state),
        _ => unreachable!(),
    };
    assert_eq!(
        json!(regions.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>()),
        row["regions"],
        "{mode} {label}"
    );
    for p in row["data"].as_array().unwrap() {
        let at = byte(&p[0]);
        for (side, expected) in [(Assoc::Before, &p[1]), (Assoc::After, &p[2])] {
            let active = match mode {
                "cpp" => cpp_language().is_active_at(state, at, side),
                "go" => go_language().is_active_at(state, at, side),
                "java" => java_language().is_active_at(state, at, side),
                "rust" => rust_language().is_active_at(state, at, side),
                _ => unreachable!(),
            };
            assert_eq!(
                json!([active, state.language_data_at::<&str>("probe", at, side)]),
                *expected,
                "{mode} {label} {at} {side:?}"
            );
        }
    }
    let indent = byte(&row["indent"][0]);
    assert_eq!(
        json!(get_indentation(state, indent, IndentOptions::default(), None).unwrap()),
        row["indent"][1],
        "{mode} {label} indent"
    );
    let fold = &row["fold"];
    let fold_result =
        foldable_in_state(state, byte(&fold[0]), byte(&fold[1])).map(|span| [span.start, span.end]);
    assert_eq!(json!(fold_result), fold[2], "{mode} {label} fold");
    for p in row["brackets"].as_array().unwrap() {
        let at = byte(&p[0]);
        let mut selected = state.clone();
        selected
            .set_selection(EditorSelection::single(at, at))
            .unwrap();
        let brackets = state_bracket_matches(&selected).unwrap();
        let hit = brackets.first().map(|b| {
            json!([
                [b.start.start, b.start.end],
                b.end.clone().map(|span| [span.start, span.end]),
                b.matched
            ])
        });
        assert_eq!(json!(hit), p[1], "{mode} {label} bracket {at}");
    }
}

#[test]
fn configured_compiled_bodies_follow_edits_and_keep_parent_scope() {
    for row in include_str!("fixtures/yaml_frontmatter_lr_bodies.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(row).unwrap();
        let mode = row["language"].as_str().unwrap();
        let stages = row["stages"].as_array().unwrap();
        let (wrapper_lang, support) = wrapper(mode, false);
        let field = wrapper_lang.state_field(support);
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([
                slot.of(field.extension()),
                bracket_matching(Default::default()),
                yaml_language().data(LanguageData::default().with("probe", "yaml")),
            ]),
        )
        .unwrap();
        let saved = state.clone();
        let inspect_field = |state: &EditorState, row: &Value| {
            let snapshot = state.context().field(&field).unwrap().unwrap();
            inspect(state, snapshot.as_ref().as_ref().unwrap(), row, mode);
        };
        inspect_field(&state, &stages[0]);
        for (edit, stage) in row["edits"].as_array().unwrap().iter().zip(&stages[1..=2]) {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(edit.clone()).unwrap();
            state
                .update(Transaction::new(
                    ChangeSet::single(Change::new(from..to, insert)).unwrap(),
                ))
                .unwrap();
            inspect_field(&state, stage);
        }
        let reject = byte(&row["reject"]);
        let invalid =
            Transaction::new(ChangeSet::single(Change::new(reject..reject + 1, "")).unwrap());
        assert!(
            matches!(
                state.update(invalid),
                Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                    _
                )))
            ),
            "{mode}: invalid edit"
        );
        inspect_field(&state, &stages[2]);
        let (other, support) = wrapper(mode, true);
        let other = other.state_field(support);
        state
            .update(Transaction::default().with_effects([slot.reconfigure(other.extension())]))
            .unwrap();
        inspect(
            &state,
            state
                .context()
                .field(&other)
                .unwrap()
                .unwrap()
                .as_ref()
                .as_ref()
                .unwrap(),
            &stages[3],
            mode,
        );
        inspect_field(&saved, &stages[4]);
    }
}
