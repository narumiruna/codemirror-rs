use codemirror_languages::language::{
    HighlightSpan, TemplateMixedParser,
    angular::{AngularDocument, angular_utf16_extension},
    vue::{VueDocument, vue_utf16_extension},
};
use codemirror_state::{
    Change, ChangeSet, Text,
    utf16::{EditorSelection, EditorState, TextInput},
};
use serde_json::{Value, json};

fn records() -> impl Iterator<Item = Value> {
    include_str!("fixtures/template_directive_edits.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn mixed_parser_keeps_region_recovery_and_empty_mounts() {
    for row in records() {
        let doc = row["doc"].as_str().unwrap();
        let at = row["at"].as_u64().unwrap() as usize;
        let del = row["del"].as_str().unwrap();
        let insert = row["insert"].as_str().unwrap();
        let angular = row["kind"] == "angular";
        let s = EditorState::new_with_extensions(
            TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
            EditorSelection::single(0, 0),
            if angular {
                angular_utf16_extension()
            } else {
                vue_utf16_extension()
            },
        )
        .unwrap();
        let parser = TemplateMixedParser::from_state_utf16(&s).unwrap().unwrap();
        let mut changed = doc.to_owned();
        changed.replace_range(at..at + del.len(), insert);
        for (text, key) in [(doc, "before"), (changed.as_str(), "after")] {
            let mut job = parser.start_utf16(text.encode_utf16().collect(), usize::MAX);
            let layers = (0..1024).find_map(|_| job.advance(1).unwrap()).unwrap();
            let groups = layers
                .iter()
                .enumerate()
                .filter(|(_, l)| l.parent == Some(0))
                .map(|(index, l)| {
                    let mut rows = Vec::new();
                    let mut pending = vec![l.tree.root_at(l.anchor.start).unwrap()];
                    while let Some(n) = pending.pop() {
                        rows.push(json!([n.name(), n.range().start, n.range().end]));
                        pending.extend(n.children().rev());
                    }
                    let scripts = layers
                        .iter()
                        .filter(|child| child.parent == Some(index))
                        .map(|l| json!([l.tree.root().name(), l.anchor.start, l.anchor.end]))
                        .collect::<Vec<_>>();
                    json!({"rows":rows,"scripts":scripts})
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(groups), row[key], "{} {key} {text}", row["kind"]);
        }
    }
}

fn marks<'a>(len: usize, spans: impl Iterator<Item = HighlightSpan<'a>>) -> String {
    let mut marks = vec![b'-'; len];
    for s in spans {
        let Some(tag) = s.tags.first().filter(|t| t.modifiers().is_empty()) else {
            continue;
        };
        let mark = match tag.name() {
            "brace" => b'B',
            "content" => b'C',
            "variableName" => b'V',
            "attributeValue" => b'A',
            _ => continue,
        };
        marks[s.range].fill(mark);
    }
    String::from_utf8(marks).unwrap()
}

macro_rules! services {
    ($doc:expr) => {{
        let doc = &$doc;
        let text = doc.text().as_str();
        let mut from = 0;
        let lines = text.split('\n').map(|line| {
            let to = from + line.len();
            let fold = doc.foldable(from, to).map(|r| [r.start, r.end]);
            let indent = doc.indentation(from, Default::default(), Default::default());
            let row = json!([from, to, fold, indent]);
            from = to + 1;
            row
        }).collect::<Vec<_>>();
        json!({ "lines": lines, "marks": marks(text.len(), doc.highlights(0..text.len()).unwrap()) })
    }};
}

#[test]
fn byte_attachments_follow_edits_crossing_template_boundaries() {
    let mut errors = Vec::new();
    for row in records() {
        let doc = row["doc"].as_str().unwrap();
        let at = row["at"].as_u64().unwrap() as usize;
        let del = row["del"].as_str().unwrap();
        let insert = row["insert"].as_str().unwrap();
        let edit = ChangeSet::single(Change::new(at..at + del.len(), insert)).unwrap();
        let undo = ChangeSet::single(Change::new(at..at + insert.len(), del)).unwrap();
        let snapshots = if row["kind"] == "angular" {
            let doc = AngularDocument::parse(Text::new(doc));
            let edited = doc.reparse(&edit).unwrap();
            let restored = edited.reparse(&undo).unwrap();
            [doc, edited, restored].map(|d| {
                let groups = d
                    .regions()
                    .iter()
                    .map(|r| {
                        let rows = r
                            .nodes()
                            .map(|n| json!([n.name(), n.range().start, n.range().end]))
                            .collect::<Vec<_>>();
                        let scripts = r
                            .scripts()
                            .iter()
                            .map(|s| {
                                json!([
                                    s.document().root().kind().name(),
                                    s.range().start,
                                    s.range().end
                                ])
                            })
                            .collect::<Vec<_>>();
                        json!({"rows":rows,"scripts":scripts})
                    })
                    .collect::<Vec<_>>();
                (json!(groups), services!(d))
            })
        } else {
            let doc = VueDocument::parse(Text::new(doc));
            let edited = doc.reparse(&edit).unwrap();
            let restored = edited.reparse(&undo).unwrap();
            [doc, edited, restored].map(|d| {
                (
                    json!(
                        d.expressions()
                            .iter()
                            .map(|s| json!([
                                s.document().root().kind().name(),
                                s.range().start,
                                s.range().end
                            ]))
                            .collect::<Vec<_>>()
                    ),
                    services!(d),
                )
            })
        };
        for ((actual, service), key) in snapshots.into_iter().zip(["before", "after", "before"]) {
            let compare = &row["services"][usize::from(key == "after")];
            if service != *compare {
                errors.push(format!(
                    "{} {key} {doc} {del:?}->{insert:?} services: {service} != {compare}",
                    row["kind"]
                ));
            }
            let expected = if row["kind"] == "angular" {
                row[key].clone()
            } else {
                json!(
                    row[key]
                        .as_array()
                        .unwrap()
                        .iter()
                        .flat_map(|g| g["scripts"].as_array().unwrap())
                        .collect::<Vec<_>>()
                )
            };
            if actual != expected {
                errors.push(format!(
                    "{} {key} {doc} {del:?}->{insert:?}: {actual} != {expected}",
                    row["kind"]
                ));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
