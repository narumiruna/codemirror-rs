use std::ops::Range;

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Text, Transaction,
    commands::CommentTokens,
    language::{
        html::{
            HtmlCustomDocument, HtmlDocument, HtmlEmbeddedDocument, HtmlEmbeddedLanguage,
            HtmlNestedLanguage, HtmlNestedParser, HtmlNesting, HtmlNode, HtmlOptions,
        },
        json::JsonDocument,
    },
    language_data::{CatalogLanguageExt, LANGUAGES, LanguageDescription},
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn snapshot(document: &HtmlDocument) -> Value {
    fn visit(node: HtmlNode<'_>, depth: usize, rows: &mut Vec<Value>) {
        let range = node.range();
        rows.push(json!([depth, node.kind().name(), range.start, range.end]));
        for child in node.children() {
            visit(child, depth + 1, rows);
        }
    }
    let mut rows = Vec::new();
    visit(document.root(), 0, &mut rows);
    let mounts: Vec<_> = document
        .mounts()
        .iter()
        .map(|mount| {
            use HtmlEmbeddedLanguage::*;
            let range = mount.range();
            let (kind, text) = match (mount.language(), mount.document()) {
                (Css, HtmlEmbeddedDocument::Css(child)) => ("css", child.text()),
                (language, HtmlEmbeddedDocument::Javascript(child)) => {
                    let kind = match language {
                        JavaScript => "js",
                        TypeScript => "ts",
                        Jsx => "jsx",
                        Tsx => "tsx",
                        Json => "json-expr",
                        _ => panic!("unexpected script route: {language:?}"),
                    };
                    (kind, child.text())
                }
                (Custom("custom-json"), HtmlEmbeddedDocument::Custom(child)) => (
                    "custom-json",
                    child.downcast_ref::<JsonDocument>().unwrap().text(),
                ),
                _ => panic!("unexpected route: {mount:?}"),
            };
            assert_eq!(text.as_str(), &document.text().as_str()[range.clone()]);
            json!([kind, range.start, range.end])
        })
        .collect();
    json!({"rows": rows, "mounts": mounts})
}

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/html_raw_open_recovery.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn edit(range: Range<usize>, insert: &str) -> ChangeSet {
    ChangeSet::single(Change::new(range, insert)).unwrap()
}

#[test]
fn missing_raw_opening_delimiter_replay() {
    let parse_json = |text| -> Box<dyn HtmlCustomDocument> { Box::new(JsonDocument::parse(text)) };
    let parser = HtmlNestedParser {
        name: "custom-json",
        parse: &parse_json,
    };
    let custom = [
        HtmlNestedLanguage {
            tag: "textarea",
            attrs: Some(&|attrs| attrs.get("mode") == Some(&"😀&amp;")),
            parser,
        },
        HtmlNestedLanguage {
            tag: "script",
            attrs: Some(&|attrs| attrs.get("mode") == Some(&"override")),
            parser,
        },
    ];
    for row in records() {
        let options = HtmlOptions {
            match_closing_tags: row["matchClosingTags"].as_bool().unwrap(),
            self_closing_tags: row["selfClosingTags"].as_bool().unwrap(),
        };
        let name = format!("{} ({options:?})", row["name"].as_str().unwrap());
        let nesting = HtmlNesting {
            nested_languages: if row["custom"].as_bool().unwrap() {
                &custom
            } else {
                &[]
            },
            ..HtmlNesting::default()
        };
        let source = row["source"].as_str().unwrap();
        let broken = row["broken"].as_str().unwrap();
        let initial = HtmlDocument::parse_with_nesting(Text::new(source), options, nesting);
        assert_eq!(snapshot(&initial), row["initial"], "{name}: {source:?}");
        let at = usize::try_from(row["at"].as_u64().unwrap()).unwrap();
        let removed = row["removed"].as_str().unwrap();
        let changed = initial
            .reparse_with_nesting(&edit(at..at + removed.len(), ""), nesting)
            .unwrap();
        let fresh = HtmlDocument::parse_with_nesting(Text::new(broken), options, nesting);
        assert_eq!(changed.text().as_str(), broken);
        assert_eq!(snapshot(&changed), row["recovered"], "edit: {name}");
        assert_eq!(snapshot(&fresh), row["recovered"], "fresh: {name}");
        let repaired = changed
            .reparse_with_nesting(&edit(at..at, removed), nesting)
            .unwrap();
        assert_eq!(repaired.text().as_str(), source);
        assert_eq!(snapshot(&repaired), row["initial"], "repair: {name}");
        assert_eq!(
            snapshot(&initial),
            row["initial"],
            "retained initial: {name}"
        );
        assert_eq!(
            snapshot(&changed),
            row["recovered"],
            "retained recovered: {name}"
        );
    }
}

fn comments(state: &EditorState) -> Value {
    let source = state.text().as_str();
    let probes: Vec<_> = source
        .char_indices()
        .map(|(at, _)| at)
        .chain([source.len()])
        .filter(|&at| !(source[..at].ends_with('\r') && source[at..].starts_with('\n')))
        .map(|at| {
            let by_side = [Assoc::Before, Assoc::After].map(|side| {
                state
                    .language_data_at::<CommentTokens>("commentTokens", at, side)
                    .into_iter()
                    .map(|tokens| tokens.line.or_else(|| tokens.block.map(|(open, _)| open)))
                    .collect::<Vec<_>>()
            });
            json!([at, by_side[0], by_side[1]])
        })
        .collect();
    json!(probes)
}

#[test]
fn recovered_mounts_supply_comment_metadata_in_the_attached_state() {
    let load = LanguageDescription::match_name(LANGUAGES, "HTML", false)
        .unwrap()
        .catalog_support_load()
        .unwrap();
    let support = load
        .load()
        .now_or_never()
        .expect("HTML catalog support is ready")
        .unwrap();
    for row in records().filter(|row| !row["comments"].is_null()) {
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let broken = row["broken"].as_str().unwrap();
        let at = usize::try_from(row["at"].as_u64().unwrap()).unwrap();
        let removed = row["removed"].as_str().unwrap();
        let mut state = EditorState::with_extensions(source, support.extension().unwrap()).unwrap();
        let retained = state.clone();
        let expected = &row["comments"];
        assert_eq!(comments(&state), expected["initial"], "initial: {name}");
        state
            .update(Transaction::new(edit(at..at + removed.len(), "")))
            .unwrap();
        assert_eq!(state.text().as_str(), broken);
        assert_eq!(comments(&state), expected["recovered"], "edit: {name}");
        state
            .update(Transaction::new(edit(at..at, removed)))
            .unwrap();
        assert_eq!(state.text().as_str(), source);
        assert_eq!(comments(&state), expected["initial"], "repair: {name}");
        assert_eq!(comments(&retained), expected["initial"], "retained: {name}");
    }
}
