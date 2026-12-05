use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Change, ChangeSet, Compartment, ConfigurationError, EditError, EditorSelection, EditorState,
    Extension, LINE_SEPARATOR, StateField, Transaction,
    commands::cursor_char_forward_logical,
    language::{
        HighlightSpan,
        lezer::ParseError,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownNodeKind, MarkdownOverlay,
            MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
        },
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::{NativeSyntax, lezer_language},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_mounted_raw_lf.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

enum Host {
    Markdown(MarkdownCodeParser),
    Yaml(StateField<Option<YamlFrontmatterDocument>>),
}

fn host(mode: &str) -> (Extension, Host) {
    let lezer = lezer_language().configure(Some(true), Some("body"));
    if mode == "yaml" {
        let field = YamlFrontmatterLanguage::with_lezer(lezer).state_field(Extension::default());
        return (field.extension(), Host::Yaml(field));
    }
    let parser = MarkdownCodeParser::Lezer(lezer);
    let named = parser.clone();
    let fallback = mode == "fallback";
    let ext = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |info| (info == "lezer-conf").then(|| named.clone())),
                fallback: fallback.then(|| parser.clone()),
            }),
            ..Default::default()
        },
    );
    (ext, Host::Markdown(parser))
}

fn policy(value: &Value) -> Extension {
    value.as_str().map_or_else(Extension::default, |separator| {
        LINE_SEPARATOR.of(separator.into())
    })
}

fn snapshot(state: &EditorState, host: &Host, expected: &Value, label: &str) {
    let regions: Vec<_> = lezer_language()
        .find_regions(state)
        .into_iter()
        .map(|r| [r.start, r.end])
        .collect();
    let mut expected_regions: Vec<[usize; 2]> =
        serde_json::from_value(expected["regions"].clone()).unwrap();
    let range = 0..state.text().len();
    let comments = match host {
        Host::Markdown(parser) => {
            let doc = markdown_snapshot(state).unwrap();
            let NativeSyntax::Markdown(markdown) = doc.syntax() else {
                unreachable!()
            };
            let fence = markdown
                .nodes()
                .find(|node| node.kind() == MarkdownNodeKind::FencedCode)
                .unwrap();
            assert!(
                doc.published_markdown_code_parser(&fence.range()) == Some(parser),
                "{label}: parser identity"
            );
            comment_ranges(doc.highlights(range).unwrap())
        }
        Host::Yaml(field) => {
            let doc = state.context().field(field).unwrap().unwrap();
            let doc = doc.as_ref().as_ref().unwrap();
            let from = &mut expected_regions[0][0];
            if state.text().splits_raw_crlf(*from) {
                let syntax_start = *from;
                *from += 1;
                let wrapper = doc.wrapper_tree().unwrap();
                let syntax_body = wrapper
                    .root()
                    .children()
                    .find(|node| node.name() == "Body")
                    .unwrap();
                assert_eq!(syntax_body.range().start, syntax_start);
            }
            assert_eq!(
                doc.body_range(),
                expected_regions[0][0]..expected_regions[0][1]
            );
            comment_ranges(doc.highlights(range).unwrap())
        }
    };
    assert_eq!(json!(comments), expected["comments"], "{label}: comments");
    assert_eq!(regions, expected_regions, "{label}: mounted regions");
}

fn comment_ranges<'a>(spans: impl IntoIterator<Item = HighlightSpan<'a>>) -> Vec<[usize; 2]> {
    spans
        .into_iter()
        .filter(|span| span.tags.iter().any(|tag| tag.name() == "lineComment"))
        .map(|span| [span.range.start, span.range.end])
        .collect()
}

fn edit(from: Range<usize>, insert: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(from, insert)).unwrap())
}

#[test]
fn comments_and_regions_use_pinned_parent_bytes_on_edits_and_retained_states() {
    for row in rows() {
        let mode = row["mode"].as_str().unwrap();
        let (extension, host) = host(mode);
        let source = row["source"].as_str().unwrap();
        let label = format!("{mode} {}", row["separator"]);
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([extension, policy(&row["separator"])]),
        )
        .unwrap();
        let retained = state.clone();
        snapshot(&state, &host, &row["before"], &label);
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        state.update(edit(from..to, &insert)).unwrap();
        assert_eq!(state.text().as_str(), row["edited"]);
        snapshot(&state, &host, &row["after"], &label);
        assert_eq!(retained.text().as_str(), source);
        snapshot(&retained, &host, &row["before"], &label);
    }
}

#[test]
fn escaped_physical_crlf_is_rejected_at_the_pinned_host_byte_and_rolls_back() {
    for row in rows() {
        let mode = row["mode"].as_str().unwrap();
        let (extension, host) = host(mode);
        let label = format!("{mode} {}", row["separator"]);
        let source = row["source"].as_str().unwrap();
        let extensions = Extension::group([extension.clone(), policy(&row["separator"])]);
        let mut state = EditorState::with_extensions(source, extensions.clone()).unwrap();
        let retained = state.clone();
        let from = row["strict"]["from"].as_u64().unwrap() as usize;
        let insert = row["strict"]["insert"].as_str().unwrap();
        let bad = format!("{}{insert}{}", &source[..from], &source[from..]);
        let check = |result| match result {
            Err(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken {
                offset, ..
            })) => {
                assert_eq!(json!(offset), row["strict"]["errorAt"], "{label}");
            }
            Ok(()) => assert!(
                row["strict"]["errorAt"].is_null(),
                "{label}: accepted escaped CRLF"
            ),
            Err(err) => panic!("{label}: {err:?}"),
        };
        let check_edit = |result: Result<(), EditError>| {
            check(result.map_err(|error| match error {
                EditError::Configuration(err) => err,
                other => panic!("{label}: {other:?}"),
            }));
        };
        check(EditorState::with_extensions(bad.clone(), extensions).map(|_| ()));
        check_edit(state.update(edit(from..from, insert)).map(|_| ()));
        if !row["strict"]["errorAt"].is_null() {
            let slot = Compartment::new();
            let mut reconfigured = EditorState::with_extensions(
                bad.as_str(),
                Extension::group([extension, slot.of(LINE_SEPARATOR.of("\r\n".into()))]),
            )
            .unwrap();
            let switch =
                Transaction::default().with_effects([slot.reconfigure(policy(&row["separator"]))]);
            check_edit(reconfigured.update(switch).map(|_| ()));
            assert_eq!(reconfigured.text().as_str(), bad);
            assert_eq!(
                reconfigured
                    .context()
                    .facet(&LINE_SEPARATOR)
                    .unwrap()
                    .as_deref(),
                Some("\r\n")
            );
            assert_eq!(state.text(), retained.text());
            assert_eq!(state.selection(), retained.selection());
            match &host {
                Host::Markdown(_) => assert!(Arc::ptr_eq(
                    &markdown_snapshot(&state).unwrap(),
                    &markdown_snapshot(&retained).unwrap()
                )),
                Host::Yaml(field) => assert!(Arc::ptr_eq(
                    &state.context().field(field).unwrap().unwrap(),
                    &retained.context().field(field).unwrap().unwrap()
                )),
            }
        }
    }
}

fn markdown_projection(state: &EditorState) -> Option<Vec<Range<usize>>> {
    let snapshot = markdown_snapshot(state)?;
    let NativeSyntax::Markdown(markdown) = snapshot.syntax() else {
        unreachable!()
    };
    Some(
        markdown
            .overlays()
            .flat_map(|overlay| match overlay {
                MarkdownOverlay::Code { ranges, .. } | MarkdownOverlay::Html { ranges } => ranges,
            })
            .collect(),
    )
}

#[test]
fn separator_only_switch_refreshes_syntax_without_moving_native_carets_or_markdown_projection() {
    let rows: Vec<_> = rows().collect();
    for lf in rows.iter().filter(|row| row["separator"] == "\n") {
        let crlf = rows
            .iter()
            .find(|row| row["mode"] == lf["mode"] && row["separator"] == "\r\n")
            .unwrap();
        let mode = lf["mode"].as_str().unwrap();
        let (extension, host) = host(mode);
        let slot = Compartment::new();
        let source = lf["source"].as_str().unwrap();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([extension, slot.of(policy(&crlf["separator"]))]),
        )
        .unwrap();
        let cr = source
            .find("😀\r\nR")
            .or_else(|| source.find("😀\r\n> R"))
            .unwrap()
            + "😀".len();
        state
            .set_selection(EditorSelection::single(cr, cr))
            .unwrap();
        let retained = state.clone();
        for row in [lf, crlf] {
            state
                .update(
                    Transaction::default()
                        .with_effects([slot.reconfigure(policy(&row["separator"]))]),
                )
                .unwrap();
            assert_eq!(state.text(), retained.text());
            assert_eq!(state.text().line_at(cr).unwrap().range.end, cr);
            assert_eq!(state.selection(), retained.selection());
            assert_eq!(markdown_projection(&state), markdown_projection(&retained));
            let mut moved = state.clone();
            let step = cursor_char_forward_logical(&moved).unwrap().unwrap();
            moved.update(step).unwrap();
            assert_eq!(moved.selection().main().head(), cr + 2);
            snapshot(&state, &host, &row["before"], mode);
            snapshot(&retained, &host, &crlf["before"], mode);
        }
    }
}
