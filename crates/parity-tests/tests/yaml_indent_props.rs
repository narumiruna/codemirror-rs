use std::sync::Arc;

use codemirror_rs::view::EditorView;
use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle, get_indentation,
        lezer::{INDENT, LrIndentStrategy},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownConfig, MarkdownParserConfig,
            markdown_with_parser,
        },
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::yaml_language,
};
use serde_json::{Value, json};

fn extension(mode: &str, published: bool) -> Extension {
    let stock = yaml_language();
    if mode == "stock" {
        return if published {
            stock.viewport_extension()
        } else {
            stock.extension()
        };
    }
    let sequence: LrIndentStrategy = Arc::new(|cx| {
        assert_eq!(
            cx.state()?
                .text()
                .as_str()
                .as_bytes()
                .get(cx.node().range().start),
            Some(&b'[')
        );
        Some(cx.continue_indent().unwrap_or(0) + 5)
    });
    let stream: LrIndentStrategy = Arc::new(|cx| {
        Some(
            cx.line_context()
                .line_indent(cx.node().range().start, Assoc::After)?
                + 11,
        )
    });
    let stop: LrIndentStrategy = Arc::new(|_| None);
    let configured = stock.with_node_props(&[INDENT.add({
        let mode = mode.to_owned();
        move |row| match (mode.as_str(), row.name()) {
            ("remove", "FlowSequence") => Some(None),
            ("remove", "FlowMapping") => Some(Some(stop.clone())),
            ("remove", _) => None,
            (_, "FlowSequence") => Some(Some(sequence.clone())),
            (_, "Stream") => Some(Some(stream.clone())),
            _ => None,
        }
    })]);
    match mode {
        "wrapper" => YamlFrontmatterLanguage::with_yaml(configured)
            .state_field(Extension::default())
            .extension(),
        "markdown" | "quoted" => {
            let named = mode == "markdown";
            let yaml = MarkdownCodeParser::Yaml(configured);
            let resolve = yaml.clone();
            markdown_with_parser(
                MarkdownConfig::default(),
                MarkdownParserConfig {
                    code_languages: Some(MarkdownCodeLanguages::Configured {
                        resolve: Arc::new(move |label| {
                            (named && label == "y").then(|| resolve.clone())
                        }),
                        fallback: (!named).then_some(yaml),
                    }),
                    ..MarkdownParserConfig::default()
                },
            )
        }
        _ if published => configured.viewport_extension(),
        _ => configured.extension(),
    }
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn inspect(state: &EditorState, probes: &Value, mode: &str) {
    for probe in probes.as_array().unwrap() {
        let at = byte(&probe[0]);
        let simulate = probe[1].as_bool().unwrap();
        let options = IndentOptions {
            simulate_break: simulate.then_some(at),
            simulate_double_break: simulate,
            ..IndentOptions::default()
        };
        let column = get_indentation(state, at, options, None).unwrap();
        assert_eq!(json!(column), probe[2], "{mode} {at} simulate={simulate}");
    }
}

#[test]
fn configured_yaml_indent_callbacks_match_pinned_editor_queries() {
    check_indents(false);
}

#[test]
fn published_yaml_indent_callbacks_match_pinned_queries() {
    check_indents(true);
}

fn check_indents(published: bool) {
    for line in include_str!("fixtures/yaml_indent_props.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] == "rows" {
            let rows = yaml_language()
                .node_types()
                .filter(|row| row.prop(&INDENT).is_some())
                .map(|row| json!([row.term(), row.name()]))
                .collect::<Vec<_>>();
            assert_eq!(json!(rows), row["rows"]);
            continue;
        }
        let mode = row["mode"].as_str().unwrap();
        if published && matches!(mode, "wrapper" | "markdown" | "quoted") {
            continue;
        }
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([
                extension(mode, published),
                INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
            ]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        inspect(view.state(), &row["before"], mode);
        let old = view.state().clone();
        let edit = &row["edit"];
        view.update(
            Transaction::new(
                ChangeSet::single(Change::new(
                    byte(&edit[0])..byte(&edit[1]),
                    edit[2].as_str().unwrap(),
                ))
                .unwrap(),
            ),
            (),
            |_| (None, ()),
        )
        .unwrap();
        let state = view.state();
        assert_eq!(state.text().as_str(), row["after"].as_str().unwrap());
        inspect(state, &row["next"], mode);
        inspect(&old, &row["before"], mode);
    }
}
