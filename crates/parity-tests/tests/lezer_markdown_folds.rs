use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Transaction,
    language::{
        fold::foldable_in_state,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_with_parser,
        },
    },
    language_data::{NativeLanguage, lezer_language},
};
use serde_json::{Value, json};

fn check(state: &EditorState, record: &Value) {
    let pair = |range: std::ops::Range<usize>| [range.start, range.end];
    let regions: Vec<_> = lezer_language()
        .find_regions(state)
        .into_iter()
        .map(pair)
        .collect();
    assert_eq!(json!(regions), record["regions"]);
    for line in record["lines"].as_array().unwrap() {
        let [from, to]: [usize; 2] = serde_json::from_value(line[0].clone()).unwrap();
        assert_eq!(
            json!(foldable_in_state(state, from, to).map(pair)),
            line[1],
            "{} at {from}..{to}",
            state.text().as_str(),
        );
    }
}

#[test]
fn stock_markdown_mounts_expose_lezer_body_folds() {
    for row in include_str!("fixtures/lezer_markdown_folds.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        for configured in [true, false] {
            let mut config = MarkdownParserConfig::default();
            match (row["mode"].as_str().unwrap(), configured) {
                ("named", false) => {
                    config.code_languages =
                        Some(MarkdownCodeLanguages::Resolve(Arc::new(|word| {
                            (word == "lezer").then_some(NativeLanguage::LezerGrammar)
                        })));
                }
                ("named", true) => {
                    config.code_languages = Some(MarkdownCodeLanguages::Configured {
                        resolve: Arc::new(|word| {
                            (word == "lezer")
                                .then(|| MarkdownCodeParser::Lezer(lezer_language().clone()))
                        }),
                        fallback: None,
                    });
                }
                ("default", false) => {
                    config.default_code_language = Some(NativeLanguage::LezerGrammar)
                }
                ("default", true) => {
                    config.code_languages = Some(MarkdownCodeLanguages::Configured {
                        resolve: Arc::new(|_| None),
                        fallback: Some(MarkdownCodeParser::Lezer(lezer_language().clone())),
                    });
                }
                _ => unreachable!("fixture mode"),
            }
            let mut state = EditorState::with_extensions(
                row["source"].as_str().unwrap(),
                markdown_with_parser(Default::default(), config),
            )
            .unwrap();
            check(&state, &row);
            if let Some(edit) = row.get("edit") {
                let retained = state.clone();
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(edit["change"].clone()).unwrap();
                let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
                state.update(Transaction::new(changes)).unwrap();
                assert_eq!(state.text().as_str(), edit["source"].as_str().unwrap());
                check(&state, edit);
                check(&retained, &row);
            }
        }
    }
}
