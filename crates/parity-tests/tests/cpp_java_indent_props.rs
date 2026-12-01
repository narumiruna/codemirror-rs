use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, get_indentation,
        java::JavaTop,
        lezer::{INDENT, LrIndentStrategy, NodePropSource, NodeType},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_with_parser,
        },
    },
    language_data::{cpp_language, java_language},
    view::EditorView,
};
use serde_json::{Value, json};

fn props(block: &'static str, mode: &str) -> Vec<NodePropSource> {
    if mode == "stock" {
        return Vec::new();
    }
    if mode == "remove" {
        return vec![
            INDENT.add(move |row| (row.is(block) || row.is("ExpressionStatement")).then_some(None)),
        ];
    }
    let condition: LrIndentStrategy = Arc::new(|cx| {
        let start = cx.node().range().start;
        assert_eq!(cx.state()?.text().slice(start..start + 2), Some("if"));
        Some(cx.continue_indent().unwrap_or(0) + 3)
    });
    let block_rule: LrIndentStrategy = Arc::new(|cx| Some(cx.base_indent()? + 7));
    vec![INDENT.add(move |row| {
        if row.is("IfStatement") {
            Some(Some(condition.clone()))
        } else if row.is(block) {
            Some(Some(block_rule.clone()))
        } else {
            None
        }
    })]
}

fn extension(language: &str, mode: &str) -> Extension {
    let child = if language == "cpp" {
        let language = cpp_language().with_node_props(&props("CompoundStatement", mode));
        if mode != "markdown" {
            return language.extension();
        }
        MarkdownCodeParser::Cpp(language)
    } else {
        let top = if language == "class" {
            JavaTop::ClassContent
        } else {
            JavaTop::Program
        };
        let language = java_language()
            .configure(Some(top), None, None)
            .with_node_props(&props("Block", mode));
        if mode != "markdown" {
            return language.extension();
        }
        MarkdownCodeParser::Java(language)
    };
    markdown_with_parser(
        MarkdownConfig::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |label| (label == "lang").then(|| child.clone())),
                fallback: None,
            }),
            ..MarkdownParserConfig::default()
        },
    )
}

#[test]
fn cpp_and_java_viewports_use_stock_replaced_and_removed_indent_rows() {
    for line in include_str!("fixtures/cpp_java_indent_props.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let (Some(language), Some(mode)) = (row["languageName"].as_str(), row["mode"].as_str())
        else {
            continue;
        };
        let cpp = language == "cpp";
        let top = match language {
            "cpp" | "java" => JavaTop::Program,
            "class" => JavaTop::ClassContent,
            _ => continue,
        };
        if mode == "markdown" {
            continue;
        }
        let extension = Extension::group([
            if cpp {
                cpp_language()
                    .with_node_props(&props("CompoundStatement", mode))
                    .viewport_extension()
            } else {
                java_language()
                    .configure(Some(top), None, None)
                    .with_node_props(&props("Block", mode))
                    .viewport_extension()
            },
            INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
        ]);
        let state =
            EditorState::with_extensions(row["source"].as_str().unwrap(), extension).unwrap();
        let mut view = EditorView::<()>::new(state);
        inspect(view.state(), &row["before"], language, mode);
        let saved = view.state().clone();
        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            number(&edit[0])..number(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        view.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
        assert_eq!(view.state().text().as_str(), row["after"].as_str().unwrap());
        inspect(view.state(), &row["next"], language, mode);
        inspect(&saved, &row["before"], language, mode);
    }
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn inspect(state: &EditorState, rows: &Value, language: &str, mode: &str) {
    for row in rows.as_array().unwrap() {
        let at = number(&row[0]);
        let sim = row[1].as_bool().unwrap();
        let options = IndentOptions {
            simulate_break: sim.then_some(at),
            simulate_double_break: sim,
            ..Default::default()
        };
        let result = get_indentation(state, at, options, None).unwrap();
        assert_eq!(json!(result), row[2], "{language} {mode} at {at} sim={sim}");
    }
}

fn indent_rows<'a>(rows: impl Iterator<Item = &'a NodeType>) -> Value {
    json!(
        rows.filter(|row| row.prop(&INDENT).is_some())
            .map(|row| json!([row.term(), row.name()]))
            .collect::<Vec<_>>()
    )
}

#[test]
fn cpp_and_java_indentation_rows_and_configured_queries_match_the_pin() {
    for line in include_str!("fixtures/cpp_java_indent_props.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] == "rows" {
            assert_eq!(indent_rows(cpp_language().node_types()), row["cpp"]);
            assert_eq!(indent_rows(java_language().node_types()), row["java"]);
            continue;
        }
        let language = row["languageName"].as_str().unwrap();
        let mode = row["mode"].as_str().unwrap();
        let ext = Extension::group([
            extension(language, mode),
            INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
        ]);
        let mut state = EditorState::with_extensions(row["source"].as_str().unwrap(), ext).unwrap();
        inspect(&state, &row["before"], language, mode);
        let saved = state.clone();
        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            number(&edit[0])..number(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        state.update(Transaction::new(changes)).unwrap();
        assert_eq!(state.text().as_str(), row["after"].as_str().unwrap());
        inspect(&state, &row["next"], language, mode);
        inspect(&saved, &row["before"], language, mode);
    }
}
