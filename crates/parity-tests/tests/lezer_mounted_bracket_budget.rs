use std::sync::Arc;

use codemirror_rs::{
    Assoc, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    commands::cursor_char_forward_logical,
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_snapshot,
            markdown_with_parser,
        },
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{NativeLanguage, lezer_language},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_mounted_bracket_budget.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn host(mode: &str) -> Extension {
    if mode == "yaml" {
        return YamlFrontmatterLanguage::with_lezer(lezer_language().clone())
            .state_field(Extension::default())
            .extension();
    }
    markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(|name| {
                    (name == "lezer").then(|| MarkdownCodeParser::Lezer(lezer_language().clone()))
                }),
                fallback: None,
            }),
            ..Default::default()
        },
    )
}

fn replay(mode: &str) {
    for row in rows().filter(|row| row["mode"] == mode) {
        let source = row["source"].as_str().unwrap();
        let separator = row["separator"].as_str();
        let raw = row["storage"] == "raw";
        for (i, limit) in row["limits"].as_array().unwrap().iter().enumerate() {
            let limit = limit.as_u64().unwrap() as usize;
            let extension = Extension::group([
                host(mode),
                separator.map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into())),
                bracket_matching(BracketMatchingOptions {
                    after_cursor: Some(true),
                    max_scan_distance: (limit != 0).then_some(limit),
                    ..Default::default()
                }),
            ]);
            let mut state = if raw {
                EditorState::with_extensions(source, extension).unwrap()
            } else {
                EditorState::create(source, None, extension).unwrap()
            };
            if raw {
                assert_eq!(state.text().as_str(), source);
            }
            let probes = row["probes"].as_array().unwrap();
            let open = probes[0]["pos"].as_u64().unwrap() as usize;
            let close = probes[1]["pos"].as_u64().unwrap() as usize - 1;
            let regions = lezer_language().find_regions(&state);
            assert!(
                [open, close]
                    .iter()
                    .all(|at| regions.iter().any(|r| r.contains(at)))
            );
            if mode == "quote" {
                let hole = state.text().as_str()[open..].find('>').unwrap() + open;
                let snapshot = markdown_snapshot(&state).unwrap();
                assert_ne!(
                    snapshot.language_at(hole, Assoc::After),
                    Some(NativeLanguage::LezerGrammar)
                );
            }
            for probe in probes {
                let pos = probe["pos"].as_u64().unwrap() as usize;
                state
                    .set_selection(EditorSelection::single(pos, pos))
                    .unwrap();
                let hits = state_bracket_matches(&state).unwrap();
                assert!(hits.len() <= 1);
                let actual = hits.first().map(|hit| {
                    json!([
                        [hit.start.start, hit.start.end],
                        hit.end.as_ref().map(|end| [end.start, end.end]),
                        hit.matched
                    ])
                });
                assert_eq!(
                    json!(actual),
                    probe["hits"][i],
                    "{mode} {separator:?} dir={} limit={limit}",
                    probe["dir"]
                );
            }
        }
    }
}

#[test]
fn markdown_fence_scan_uses_host_line_chunks() {
    replay("markdown");
}

#[test]
fn quoted_fence_scan_counts_holes_in_host_bytes() {
    replay("quote");
}

#[test]
fn frontmatter_body_scan_uses_host_line_chunks() {
    replay("yaml");
}

#[test]
fn raw_crlf_bytes_can_contribute_to_the_budget_but_are_not_delimiters() {
    for row in rows().filter(|row| {
        row["storage"] == "raw" && matches!(row["separator"].as_str(), Some("\n" | "\r\n"))
    }) {
        let separator = row["separator"].as_str().unwrap();
        let mode = row["mode"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let open = source.find('(').unwrap();
        let close = source.find(')').unwrap();
        let cr = source[open..].find('\r').unwrap() + open;
        for (pos, pairs) in [
            (open, "(\r"),
            (open, "(\n"),
            (close + 1, "\r)"),
            (close + 1, "\n)"),
        ] {
            for limit in [1, 2, 10_000] {
                let mut state = EditorState::with_extensions(
                    source,
                    Extension::group([
                        host(mode),
                        LINE_SEPARATOR.of(separator.into()),
                        bracket_matching(BracketMatchingOptions {
                            brackets: Some(pairs.into()),
                            max_scan_distance: Some(limit),
                            ..Default::default()
                        }),
                    ]),
                )
                .unwrap();
                state
                    .set_selection(EditorSelection::single(pos, pos))
                    .unwrap();
                for hit in state_bracket_matches(&state).unwrap() {
                    assert!(hit.end.is_none(), "{mode} {pairs:?} limit={limit}: {hit:?}");
                }
                for at in cr..=cr + 2 {
                    state
                        .set_selection(EditorSelection::single(at, at))
                        .unwrap();
                    assert!(state_bracket_matches(&state).unwrap().is_empty());
                }
            }
        }
        if separator != "\n" {
            continue;
        }
        // The same bytes can have different caret geometry when parsed as LF lines.
        let mut state = EditorState::with_line_separator(
            source,
            "\n",
            Extension::group([
                host(mode),
                bracket_matching(BracketMatchingOptions {
                    brackets: Some("(\r".into()),
                    max_scan_distance: Some(1),
                    ..Default::default()
                }),
            ]),
        )
        .unwrap();
        assert!(!state.text().splits_raw_crlf(cr + 1));
        state
            .set_selection(EditorSelection::single(open, open))
            .unwrap();
        let hits = state_bracket_matches(&state).unwrap();
        assert_eq!(hits.len(), 1, "{mode}");
        assert_eq!(hits[0].end, Some(cr..cr + 1), "{mode}");
        assert!(hits[0].matched, "{mode}");
    }
}

#[test]
fn scan_chunks_do_not_split_a_native_crlf_caret_step() {
    for row in rows().filter(|row| row["storage"] == "raw" && row["separator"] == "\n") {
        let mode = row["mode"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let cr = source.find("😀\r\n").unwrap() + "😀".len();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([
                host(mode),
                LINE_SEPARATOR.of("\n".into()),
                bracket_matching(BracketMatchingOptions::default()),
            ]),
        )
        .unwrap();
        assert_eq!(state.text().line_at(cr).unwrap().range.end, cr);
        assert!(state.text().splits_raw_crlf(cr + 1));
        state
            .set_selection(EditorSelection::single(cr + 1, cr + 1))
            .unwrap();
        assert!(state_bracket_matches(&state).unwrap().is_empty());
        state
            .set_selection(EditorSelection::single(cr, cr))
            .unwrap();
        let step = cursor_char_forward_logical(&state).unwrap().unwrap();
        state.update(step).unwrap();
        assert_eq!(state.selection().main().head(), cr + 2);
    }
}
