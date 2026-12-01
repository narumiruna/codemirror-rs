use std::sync::Arc;

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::{
        brackets::{
            BracketConfig, BracketDirection, BracketMatch, BracketMatchingOptions,
            bracket_matching, state_bracket_matches,
        },
        json::select_json_parent_syntax,
        markdown::{MarkdownCodeLanguages, MarkdownParserConfig, markdown_with_parser},
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{NativeLanguage, NativeSyntax, attached_language_snapshot, json_language},
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

fn with_side(hit: BracketMatch) -> Value {
    json!([
        [hit.start.start, hit.start.end, hit.matched],
        hit.end.map(|end| (end.start, end.end, hit.matched)),
    ])
}

fn marks(state: &EditorState) -> Vec<(usize, usize, bool)> {
    let mut marks = state_bracket_matches(state)
        .unwrap()
        .into_iter()
        .flat_map(|hit| {
            let row = |range: std::ops::Range<usize>| (range.start, range.end, hit.matched);
            [Some(row(hit.start)), hit.end.map(row)]
                .into_iter()
                .flatten()
        })
        .collect::<Vec<_>>();
    marks.sort_unstable();
    marks
}

#[test]
fn mounted_json_brackets_accept_real_line_endpoints() {
    for row in include_str!("fixtures/json_mounted_bracket_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let support = match mode {
            "markdown" => markdown_with_parser(
                Default::default(),
                MarkdownParserConfig {
                    code_languages: Some(MarkdownCodeLanguages::Resolve(Arc::new(|name| {
                        (name == "json").then_some(NativeLanguage::Json)
                    }))),
                    ..Default::default()
                },
            ),
            "frontmatter" => YamlFrontmatterLanguage::new(NativeLanguage::Json)
                .state_field(Extension::default())
                .extension(),
            _ => panic!("unknown JSON mount {mode}"),
        };
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let mut state = EditorState::create_from_text(
            Text::from_lines(&lines),
            None,
            Extension::group([
                support,
                LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
                bracket_matching(BracketMatchingOptions {
                    brackets: Some(row["brackets"].as_str().unwrap().into()),
                    ..Default::default()
                }),
            ]),
        )
        .unwrap();
        for check in row["checks"].as_array().unwrap() {
            let at: usize = serde_json::from_value(check[0].clone()).unwrap();
            state
                .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
                .unwrap();
            assert_eq!(json!(marks(&state)), check[1], "{mode} at {at}");
        }
    }
}

#[test]
fn json_bracket_and_parent_queries_keep_real_line_endpoints() {
    for row in include_str!("fixtures/json_bracket_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = &row["name"];
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let text = Text::from_lines(&lines);
        let pairs = row["options"]["brackets"].as_str().unwrap_or_default();
        let limit = row["options"]["maxScanDistance"]
            .as_u64()
            .map(|n| n.try_into().unwrap());
        let config = BracketConfig {
            brackets: pairs,
            max_scan_distance: limit.unwrap_or(0),
            ..Default::default()
        };
        let options = BracketMatchingOptions {
            brackets: Some(pairs.into()),
            max_scan_distance: limit,
            ..Default::default()
        };
        let create = |support| {
            EditorState::create_from_text(
                text.clone(),
                None,
                Extension::group([
                    LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
                    bracket_matching(options.clone()),
                    support,
                ]),
            )
            .unwrap()
        };
        let mut state = create(json_language().extension());
        let snapshot = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Json(doc) = snapshot.syntax() else {
            panic!("expected JSON")
        };
        let mut view = EditorView::<()>::new(create(json_language().viewport_extension().unwrap()));
        assert!(view.force_json_parsing(text.len(), 20_000).unwrap());
        for check in row["checks"].as_array().unwrap() {
            let at = serde_json::from_value::<usize>(check[0].clone()).unwrap();
            let selection = EditorSelection::single(at, at);
            state
                .update(Transaction::default().with_selection(selection.clone()))
                .unwrap();
            view.set_selection(selection).unwrap();
            assert_eq!(json!(marks(&state)), check[1], "{name} synchronous {at}");
            assert_eq!(
                json!(marks(view.state())),
                check[1],
                "{name} published {at}"
            );
            for (index, dir) in [BracketDirection::Backward, BracketDirection::Forward]
                .into_iter()
                .enumerate()
            {
                let hit = doc.match_bracket_at(at, dir, config).map(with_side);
                assert_eq!(json!(hit), check[2][index], "{name} {dir:?} {at}");
            }
        }
        if !row["parent"].is_null() {
            let (at, anchor, head, undirectional): (usize, usize, usize, bool) =
                serde_json::from_value(row["parent"].clone()).unwrap();
            let selection = EditorSelection::single(at, at);
            state
                .update(Transaction::default().with_selection(selection.clone()))
                .unwrap();
            view.set_selection(selection).unwrap();
            for state in [&state, view.state()] {
                let tx = select_json_parent_syntax(state, None)
                    .unwrap()
                    .expect("parent syntax");
                let selected = tx.selection().unwrap().main();
                assert_eq!(
                    (selected.anchor(), selected.head(), selected.undirectional()),
                    (anchor, head, undirectional)
                );
            }
        }
    }
}
