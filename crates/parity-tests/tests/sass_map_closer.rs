use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        IndentOptions, StreamSettings, TagModifier,
        css::CssPropertySnapshot,
        sass::{SassDialect, SassDocument, sass_completion_source_with_properties},
    },
};
use serde_json::{Value, json};

fn check_replay(case: &str, dialect: SassDialect) {
    let mut rows = include_str!("fixtures/sass_map_closer.jsonl")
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
    let rows = rows
        .filter(|row| row["caseName"] == case)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 3);
    let mut previous = None::<SassDocument>;
    for (step, row) in rows.into_iter().enumerate() {
        let source = row["source"].as_str().unwrap();
        let fresh = SassDocument::parse(Text::new(source), dialect);
        check_snapshot(
            &fresh,
            &row,
            &properties,
            &format!("{case}, step {step}, fresh"),
        );
        previous = Some(if let Some(doc) = &previous {
            let change = row["change"].as_array().unwrap();
            let insert = change[2].as_str().unwrap();
            assert_eq!(insert, if step == 1 { "" } else { ")" });
            let change = Change::new(offset(&change[0])..offset(&change[1]), insert);
            let edited = doc.reparse(&ChangeSet::single(change).unwrap()).unwrap();
            check_snapshot(
                &edited,
                &row,
                &properties,
                &format!("{case}, step {step}, edited"),
            );
            edited
        } else {
            assert!(row["change"].is_null());
            fresh
        });
    }
}

fn check_snapshot(doc: &SassDocument, row: &Value, properties: &CssPropertySnapshot, label: &str) {
    assert_eq!(doc.text().as_str(), row["source"].as_str().unwrap());
    let nodes = doc.nodes().map(|node| {
        let range = node.range();
        let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
        (node.name(), range.start, range.end, depth)
    });
    assert_eq!(
        json!(nodes.collect::<Vec<_>>()),
        row["nodes"],
        "{label}: nodes"
    );

    let highlights = doc.highlights(0..doc.text().len()).unwrap().map(|span| {
        let [tag] = span.tags else {
            panic!("expected one Sass tag")
        };
        let name = match (tag.name(), tag.modifiers()) {
            ("variableName", [TagModifier::Special]) => "variableName.special",
            (name, []) => name,
            (_, mods) => panic!("unexpected tag modifiers: {mods:?}"),
        };
        (span.range.start, span.range.end, name)
    });
    assert_eq!(
        json!(highlights.collect::<Vec<_>>()),
        row["highlights"],
        "{label}: highlights"
    );

    let lines = (1..=doc.text().line_count()).map(|number| {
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
    });
    assert_eq!(
        json!(lines.collect::<Vec<_>>()),
        row["lines"],
        "{label}: lines"
    );

    for probe in row["completion"].as_array().unwrap() {
        let at = offset(&probe[0]);
        let result = sass_completion_source_with_properties(doc, at, false, properties)
            .unwrap_or_else(|| panic!("{label}: no completion at byte {at}"));
        let options: Vec<_> = result
            .options
            .iter()
            .map(|item| (&item.label, &item.kind))
            .collect();
        assert_eq!(
            json!([at, result.from, result.to, options]),
            *probe,
            "{label}: completion"
        );
    }
}

fn offset(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn scss_recovers_a_map_before_semicolon() {
    check_replay("SCSS trailing comma", SassDialect::Scss);
}

#[test]
fn scss_recovers_a_map_before_block_close() {
    check_replay("SCSS map before brace", SassDialect::Scss);
}

#[test]
fn indented_sass_recovers_a_map_after_a_string_value() {
    check_replay("indented string value", SassDialect::Indented);
}

#[test]
fn indented_sass_recovers_an_outer_map_before_newline() {
    check_replay("indented nested value", SassDialect::Indented);
}
