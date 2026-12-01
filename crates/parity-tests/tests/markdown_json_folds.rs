use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    language::{
        fold::foldable_in_state,
        lezer::{FOLD, LrFoldCallback},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_with_parser,
        },
    },
    language_data::{NativeLanguage, json_language},
};
use serde_json::Value;

#[test]
fn stock_json_in_markdown_folds_in_original_source_bytes() {
    replay(false);
}

#[test]
fn configured_json_in_markdown_uses_its_own_fold_rule() {
    replay(true);
}

fn replay(configured: bool) {
    let code_languages = if configured {
        let fold: LrFoldCallback = Arc::new(|node, _| {
            let range = node.fold_inside()?;
            Some(range.start + 1..range.end)
        });
        let language = json_language().with_node_props(&[
            FOLD.add(move |row| (row.name() == "Array").then(|| Some(fold.clone())))
        ]);
        MarkdownCodeLanguages::Configured {
            resolve: Arc::new(move |name| {
                (name == "json").then(|| MarkdownCodeParser::Json(language.clone()))
            }),
            fallback: None,
        }
    } else {
        MarkdownCodeLanguages::Resolve(Arc::new(|name| {
            (name == "json").then_some(NativeLanguage::Json)
        }))
    };
    let extension = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(code_languages),
            ..Default::default()
        },
    );
    let parser = if configured { "configured" } else { "stock" };
    for row in include_str!("fixtures/markdown_json_folds_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        if row["parser"] != parser {
            continue;
        }
        let kind = row["kind"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let mut state = EditorState::with_extensions(source, extension.clone()).unwrap();
        let retained = state.clone();
        check(&state, &row["before"], kind);
        let at = source.find('💡').unwrap();
        let edit = ChangeSet::single(Change::new(at..at + '💡'.len_utf8(), "月")).unwrap();
        state.update(Transaction::new(edit)).unwrap();
        assert_eq!(state.text().as_str(), row["edited"].as_str().unwrap());
        check(&state, &row["after"], kind);
        check(&retained, &row["before"], kind);
    }
}

fn check(state: &EditorState, probes: &Value, kind: &str) {
    for probe in probes.as_array().unwrap() {
        let [start, end]: [usize; 2] = serde_json::from_value(probe[0].clone()).unwrap();
        let expected: Option<[usize; 2]> = serde_json::from_value(probe[1].clone()).unwrap();
        let fold = foldable_in_state(state, start, end).map(|range| [range.start, range.end]);
        assert_eq!(fold, expected, "{kind} fence, line {start}..{end}");
    }
}
