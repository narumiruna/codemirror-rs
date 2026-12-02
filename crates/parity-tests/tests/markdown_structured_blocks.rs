use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::markdown::{
        MarkdownCodeLanguages, MarkdownDocument, MarkdownNode, MarkdownParserConfig,
        markdown_snapshot, markdown_with_parser,
    },
    language_data::{NativeLanguage, NativeSyntax, SupportedDocument},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/markdown_structured_blocks.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn lines(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect()
}

fn resolve(info: &str) -> Option<NativeLanguage> {
    (info == "json").then_some(NativeLanguage::Json)
}

fn markdown() -> Extension {
    markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Resolve(Arc::new(resolve))),
            ..Default::default()
        },
    )
}

fn extension(row: &Value) -> Extension {
    Extension::group([
        markdown(),
        LINE_SEPARATOR.of(row["separator"].as_str().unwrap().to_owned()),
    ])
}

fn document(snapshot: &SupportedDocument) -> &MarkdownDocument {
    let NativeSyntax::Markdown(doc) = snapshot.syntax() else {
        panic!("expected Markdown");
    };
    doc
}

fn host_rows(text: &Text, node: &MarkdownNode, depth: usize, out: &mut Vec<Value>) {
    let Range { start, end } = node.range();
    assert!(text.slice(start..end).is_some(), "invalid UTF-8 range");
    out.push(json!([depth, node.kind().name(), start, end]));
    for child in node.children() {
        assert!(start <= child.range().start && child.range().end <= end);
        host_rows(text, child, depth + 1, out);
    }
}

fn check(doc: &MarkdownDocument, expected: &Value, label: &str) {
    let mut nodes = Vec::new();
    host_rows(doc.text(), doc.root(), 0, &mut nodes);
    assert_eq!(json!(nodes), expected["nodes"], "{label}: outer Markdown");
    let mounts = doc
        .mounts(resolve)
        .map(|mount| {
            let name = match mount.language() {
                NativeLanguage::Html => "Document",
                NativeLanguage::Json => "JsonText",
                other => panic!("unexpected Markdown mount: {other:?}"),
            };
            let ranges: Vec<_> = mount.source_ranges().map(|r| [r.start, r.end]).collect();
            let source: String = ranges
                .iter()
                .map(|&[from, to]| doc.text().slice(from..to).unwrap())
                .collect();
            assert_eq!(mount.syntax().text().as_str(), source, "{label}");
            json!([name, ranges])
        })
        .collect::<Vec<_>>();
    assert_eq!(json!(mounts), expected["mounts"], "{label}: mounts");
}

fn check_snapshot(snapshot: &SupportedDocument, expected: &Value, label: &str) {
    check(document(snapshot), expected, label);
    let mut mounted = Vec::new();
    for mount in expected["mounts"].as_array().unwrap() {
        let language = if mount[0] == "JsonText" {
            NativeLanguage::Json
        } else {
            NativeLanguage::Html
        };
        let ranges: Vec<[usize; 2]> = serde_json::from_value(mount[1].clone()).unwrap();
        mounted.extend(ranges.into_iter().map(|[from, to]| (from..to, language)));
    }
    for (at, _) in snapshot.text().as_str().char_indices() {
        let expected = mounted
            .iter()
            .find(|(r, _)| r.contains(&at))
            .map_or(NativeLanguage::Markdown, |(_, language)| *language);
        assert_eq!(
            snapshot.language_at(at, Assoc::After),
            Some(expected),
            "{label} byte {at}"
        );
    }
}

#[test]
fn only_stored_line_boundaries_split_markdown_blocks() {
    for row in rows().filter(|row| row["edits"].is_null()) {
        let name = row["name"].as_str().unwrap();
        let lines = lines(&row["lines"]);
        let text = Text::from_lines(&lines);
        let policy = extension(&row);
        let joined = lines.join(row["separator"].as_str().unwrap());
        for state in [
            EditorState::create_from_text(text.clone(), None, policy.clone()).unwrap(),
            EditorState::create(&joined, None, policy).unwrap(),
        ] {
            assert_eq!(state.text(), &text, "{name}");
            let snapshot = markdown_snapshot(&state).unwrap();
            check_snapshot(&snapshot, &row["expected"], name);
        }
        let doc = MarkdownDocument::parse(text);
        check(&doc, &row["expected"], name);
    }
}

#[test]
fn raw_lf_and_default_editor_creation_still_recognize_the_json_fence() {
    let row = rows().next().unwrap();
    let raw = lines(&row["lines"]).join("\n");
    let doc = MarkdownDocument::parse(Text::new(&raw));
    check(&doc, &row["reindexed"], "raw standalone");
    let state = EditorState::create(&raw, None, markdown()).unwrap();
    let snapshot = markdown_snapshot(&state).unwrap();
    check_snapshot(&snapshot, &row["reindexed"], "default editor");
}

#[test]
fn raw_lf_to_mixed_text_keeps_safe_incremental_reuse() {
    let text = Text::new("# Before\n\nold\n\n# Anchor\n\nfinish");
    let old = MarkdownDocument::parse(text);
    let from = old.text().as_str().find("old").unwrap();
    let changes = ChangeSet::single(Change::from_text(
        from..from + 3,
        Text::from_lines(&["é😀"]),
    ))
    .unwrap();
    let edited = old.reparse(&changes).unwrap();
    assert!(edited.text().has_explicit_lines());
    let cold = MarkdownDocument::parse(edited.text().clone());
    assert_eq!(edited.root(), cold.root());
    assert_eq!(edited.reused_blocks(), 2);
    assert!(edited.parsed_bytes() < edited.text().len());
}

#[test]
fn mixed_text_restores_only_recorded_crlf_offsets() {
    let inline = "```json\r\n[0]\r\n```";
    let first = format!("é😀\r\n{inline}");
    let text = Text::from_lines(&[&first, "tail"]).append("\r\n\r\n```json\r\n[1]\r\n```\r\n");
    let doc = MarkdownDocument::parse(text.clone());
    let source = text.as_str();
    let code = source.find(inline).unwrap();
    let fence = source.rfind("```json").unwrap();
    let body = source.find("[1]").unwrap();
    let close = source.rfind("```").unwrap();
    check(
        &doc,
        &json!({
            "nodes": [
                (0, "Document", 0, text.len()),
                (1, "Paragraph", 0, first.len() + "\ntail".len()),
                (2, "InlineCode", code, code + inline.len()),
                (3, "CodeMark", code, code + 3),
                (3, "CodeMark", code + inline.len() - 3, code + inline.len()),
                (1, "FencedCode", fence, close + 3),
                (2, "CodeMark", fence, fence + 3),
                (2, "CodeInfo", fence + 3, fence + 7),
                (2, "CodeText", body, body + 3),
                (2, "CodeMark", close, close + 3)
            ],
            "mounts": [["JsonText", [[body, body + 3]]]]
        }),
        "mixed structured text and recorded CRLF",
    );
}

#[test]
fn line_marker_edits_replace_mounts_and_keep_retained_trees() {
    let row = rows().last().unwrap();
    let text = Text::from_lines(&lines(&row["lines"]));
    let mut state = EditorState::create_from_text(text.clone(), None, extension(&row)).unwrap();
    let old = markdown_snapshot(&state).unwrap();
    let mut retained = vec![(Arc::clone(&old), &row["expected"])];
    for (i, edit) in row["edits"].as_array().unwrap().iter().enumerate() {
        let expected = &edit["expected"];
        let from: usize = serde_json::from_value(edit["from"].clone()).unwrap();
        let to: usize = serde_json::from_value(edit["to"].clone()).unwrap();
        let insert = Text::from_lines(&lines(&edit["insert"]));
        let changes = ChangeSet::single(Change::from_text(from..to, insert)).unwrap();
        state.update(Transaction::new(changes)).unwrap();
        let snapshot = markdown_snapshot(&state).unwrap();
        let doc = document(&snapshot);
        if i < 2 {
            assert_eq!(doc.text().as_str(), text.as_str(), "line-marker-only edit");
            assert_eq!(
                doc.text().line_count(),
                text.line_count() + if i == 0 { 3 } else { 0 }
            );
        }
        check_snapshot(&snapshot, expected, "edited state");
        let fresh =
            EditorState::create_from_text(state.text().clone(), None, extension(&row)).unwrap();
        let fresh = markdown_snapshot(&fresh).unwrap();
        assert_eq!(doc.root(), document(&fresh).root());
        assert_eq!(
            snapshot.highlights(0..doc.text().len()),
            fresh.highlights(0..doc.text().len())
        );
        // Removing the fence can swallow the old tail paragraph used as the
        // suffix anchor. That edit still reuses the unchanged prefix heading.
        assert!(doc.reused_blocks() >= if i == 1 { 1 } else { 2 });
        if i != 1 {
            assert!(doc.parsed_bytes() < doc.text().len());
        }
        retained.push((snapshot, expected));
    }
    assert_eq!(old.text(), &text);
    for (snapshot, expected) in retained {
        check_snapshot(&snapshot, expected, "retained snapshot");
    }
}
