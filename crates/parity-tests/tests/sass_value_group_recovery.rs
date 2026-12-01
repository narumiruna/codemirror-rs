use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings, TagModifier,
        css::CssPropertySnapshot,
        sass::{SassDialect, SassDocument, sass_completion_source_with_properties},
    },
};
use serde_json::{Value, json};

fn check_replay(dialect: SassDialect, label: &str) {
    let mut rows = include_str!("fixtures/sass_value_group_recovery.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let properties = CssPropertySnapshot::from_style_keys(
        header["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| key.as_str().unwrap()),
    );
    let rows: Vec<_> = rows.filter(|row| row["caseName"] == label).collect();
    let names: Vec<_> = rows
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["closed group", "delete closer", "restore closer"]);
    let mut prior = None::<SassDocument>;
    let mut failures = Vec::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let fresh = SassDocument::parse(Text::new(source), dialect);
        let edited = if let Some(change) = row["change"].as_array() {
            let start = offset(&change[0]);
            let end = offset(&change[1]);
            let insert = change[2].as_str().unwrap();
            let changes = ChangeSet::single(Change::new(start..end, insert)).unwrap();
            Some(prior.as_ref().unwrap().reparse(&changes).unwrap())
        } else {
            None
        };
        for (mode, doc) in [("fresh", &fresh)]
            .into_iter()
            .chain(edited.as_ref().map(|doc| ("edited", doc)))
        {
            assert_eq!(doc.text().as_str(), source);
            assert_eq!(doc.dialect(), dialect);
            if name == "delete closer" {
                assert_eq!(doc.reuse_stats(), Default::default());
            }
            let mut check = |key: &str, actual: Value| {
                if actual != row[key] {
                    failures.push(format!(
                        "{name} ({mode}), {key}: got {actual}, expected {}",
                        row[key]
                    ));
                }
            };
            check(
                "completion",
                json!(
                    row["completion"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|probe| {
                            let at = offset(&probe[0]);
                            sass_completion_source_with_properties(doc, at, false, &properties)
                                .map_or_else(
                                    || json!([at, null]),
                                    |result| {
                                        let options: Vec<_> = result
                                            .options
                                            .iter()
                                            .map(|item| (&item.label, &item.kind))
                                            .collect();
                                        json!([at, result.from, result.to, options])
                                    },
                                )
                        })
                        .collect::<Vec<_>>()
                ),
            );
            check(
                "errors",
                json!(
                    doc.nodes()
                        .filter(|node| node.is_error())
                        .map(|node| {
                            let (start, end) = (node.range().start, node.range().end);
                            (node.parent().unwrap().name(), start, end)
                        })
                        .collect::<Vec<_>>()
                ),
            );
            check(
                "nodes",
                json!(
                    doc.nodes()
                        .map(|node| {
                            let depth =
                                std::iter::successors(node.parent(), |parent| parent.parent())
                                    .count();
                            let range = node.range();
                            (node.name(), range.start, range.end, depth)
                        })
                        .collect::<Vec<_>>()
                ),
            );
            check(
                "highlights",
                json!(
                    doc.highlights(0..source.len())
                        .unwrap()
                        .map(|span| {
                            let [tag] = span.tags else {
                                panic!("expected one Sass tag")
                            };
                            let name = match (tag.name(), tag.modifiers()) {
                                ("variableName", [TagModifier::Special]) => "variableName.special",
                                (name, []) => name,
                                (_, mods) => panic!("unexpected tag modifiers: {mods:?}"),
                            };
                            (span.range.start, span.range.end, name)
                        })
                        .collect::<Vec<_>>()
                ),
            );
            check(
                "lines",
                json!(
                    (1..=doc.text().line_count())
                        .map(|number| {
                            let line = doc.text().line(number).unwrap().range;
                            let indent = doc.indentation(
                                line.start,
                                StreamSettings::default(),
                                IndentOptions::default(),
                            );
                            let fold = doc
                                .foldable(line.start, line.end)
                                .map(|range| [range.start, range.end]);
                            (indent, fold)
                        })
                        .collect::<Vec<_>>()
                ),
            );
        }
        prior = Some(edited.unwrap_or(fresh));
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

fn offset(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn scss_recovers_a_group_before_semicolon() {
    check_replay(SassDialect::Scss, "semicolon");
}

#[test]
fn indented_sass_recovers_a_group_before_newline() {
    check_replay(SassDialect::Indented, "newline");
}

#[test]
fn scss_recovers_a_group_before_block_close() {
    check_replay(SassDialect::Scss, "group before brace");
}

#[test]
fn scss_recovers_a_call_before_block_close() {
    check_replay(SassDialect::Scss, "call before brace");
}

#[test]
fn scss_recovers_an_empty_call_before_block_close() {
    check_replay(SassDialect::Scss, "empty call before brace");
}
