use std::ops::Range;

use codemirror_rs::{
    language::{
        HighlightTag, TagModifier,
        lezer::{UnitHighlightSnapshot, style_tags, unit_highlight_snapshot},
        lezer_grammar::LezerUnitViewport,
    },
    language_data::{NativeLanguage, go_language, json_language, lezer_language, wast_language},
    utf16::{ChangeSpec, EditorSelection, EditorState, Extension, Text, TextInput},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/unit_lr_highlights.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn document(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn state(doc: &Text, extensions: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        extensions,
    )
    .unwrap()
}

fn spans(snapshot: &UnitHighlightSnapshot, range: Range<usize>) -> Value {
    let mut runs: Vec<(usize, usize, String)> = Vec::new();
    for span in snapshot.highlights(range.clone()).unwrap() {
        assert!(range.start <= span.range.start && span.range.end <= range.end);
        let tags = span
            .tags
            .iter()
            .map(|tag| match tag.modifiers() {
                [] => tag.name(),
                [TagModifier::Definition] if tag.name() == "variableName" => {
                    "definition(variableName)"
                }
                _ => panic!("unrecorded tag {tag:?}"),
            })
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(last) = runs.last_mut()
            && last.1 == span.range.start
            && last.2 == tags
        {
            last.1 = span.range.end;
        } else {
            runs.push((span.range.start, span.range.end, tags));
        }
    }
    json!(runs)
}

#[test]
fn exact_units_and_configured_tags_match_pinned_lr_languages() {
    for row in rows().filter(|row| row["name"] != "viewport") {
        let mut props = Vec::new();
        if row["configured"] == true {
            props.push(
                style_tags(
                    row["rules"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(selector, values)| {
                            let tags = values
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|value| HighlightTag::new(value.as_str().unwrap()))
                                .collect();
                            (selector.as_str(), tags)
                        }),
                )
                .unwrap(),
            );
        }
        let (kind, extension) = match row["name"].as_str().unwrap() {
            "go" => (
                NativeLanguage::Go,
                go_language().with_node_props(&props).utf16_extension(),
            ),
            "lezer" => (
                NativeLanguage::LezerGrammar,
                lezer_language().with_node_props(&props).utf16_extension(),
            ),
            "wast" => (
                NativeLanguage::Wast,
                wast_language().with_node_props(&props).utf16_extension(),
            ),
            "json" => (
                NativeLanguage::Json,
                json_language().with_node_props(&props).utf16_extension(),
            ),
            _ => unreachable!(),
        };
        let doc = document(&row);
        let state = state(&doc, extension);
        let initial = unit_highlight_snapshot(&state).unwrap().unwrap();
        assert_eq!(
            initial.highlight_context(0..doc.len()).unwrap().language(),
            kind.highlight_id()
        );
        assert!(initial.highlights(0..doc.len() + 1).is_none());
        assert!(initial.highlights(Range { start: 2, end: 1 }).is_none());
        let (from, to, insert): (usize, usize, Vec<u16>) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let edited = state
            .update_specs(
                &[ChangeSpec {
                    range: from..to,
                    insert: TextInput::Units(&insert),
                }],
                None,
            )
            .unwrap()
            .state;
        let next = unit_highlight_snapshot(&edited).unwrap().unwrap();
        let clips: Vec<(usize, usize)> = serde_json::from_value(row["clips"].clone()).unwrap();
        for (index, (from, to)) in clips.into_iter().enumerate() {
            for (snapshot, expected) in [(&initial, "initial"), (&next, "edited")] {
                assert_eq!(
                    spans(snapshot, from..to),
                    row[expected][index],
                    "{} configured={} {expected} clip {index}",
                    row["name"],
                    row["configured"]
                );
            }
        }
    }
}

#[test]
fn only_published_active_viewport_syntax_supplies_highlights() {
    let row = rows().find(|row| row["name"] == "viewport").unwrap();
    let doc = document(&row);
    let cold = state(
        &doc,
        Extension::group([
            lezer_language().viewport_extension_utf16(),
            go_language().utf16_extension(),
        ]),
    );
    let split = row["split"].as_u64().unwrap() as usize;
    let mut worker = LezerUnitViewport::default();
    assert!(worker.ensure(&cold, split, 1000).unwrap().1.is_some());
    assert!(unit_highlight_snapshot(&cold).unwrap().is_none());
    let published = worker.force(&cold, split, 0).unwrap().unwrap().state;
    let partial = unit_highlight_snapshot(&published).unwrap().unwrap();
    let end = row["treeEnd"].as_u64().unwrap() as usize;
    assert_eq!(
        partial.highlight_context(0..end).unwrap().language(),
        NativeLanguage::LezerGrammar.highlight_id()
    );
    assert!(partial.highlight_context(0..end + 1).is_none());
    let full = worker
        .force(&published, doc.len(), 1000)
        .unwrap()
        .unwrap()
        .state;
    assert_eq!(
        spans(
            &unit_highlight_snapshot(&full).unwrap().unwrap(),
            0..doc.len()
        ),
        row["full"]
    );
    assert_eq!(spans(&partial, 0..doc.len()), row["partial"]);
    assert!(unit_highlight_snapshot(&cold).unwrap().is_none());
}
