use codemirror_rs::{
    EditError, RangeValue,
    utf16::{
        ChangeSet, Text, UnitRange,
        view::decorations::{
            Decoration, DecorationKind, DecorationSet, DecorationSetError, LineDecoration,
            MarkDecoration, ReplaceSpec, WidgetSpec,
        },
    },
};
use serde_json::{Value, json};

type Decor = Decoration<String>;

fn decoration(spec: &Value) -> UnitRange<Decor> {
    let name = spec["label"].as_str().map(str::to_owned);
    let start = spec["inclusiveStart"].as_bool();
    let end = spec["inclusiveEnd"].as_bool();
    let block = spec["block"].as_bool().unwrap_or(false);
    let value = match spec["kind"].as_str().unwrap() {
        "mark" => Decor::mark(
            MarkDecoration::new(name.unwrap())
                .with_inclusive_edges(start.unwrap_or(false), end.unwrap_or(false)),
        ),
        "line" => Decor::line(LineDecoration::new(name.unwrap())),
        "widget" => Decor::widget(
            name.unwrap(),
            WidgetSpec {
                side: serde_json::from_value(spec["side"].clone()).unwrap_or_default(),
                block,
                inline_order: spec["inlineOrder"].as_bool().unwrap_or(false),
            },
        ),
        "replace" => Decor::replace(
            name,
            ReplaceSpec {
                block,
                inclusive: spec["inclusive"].as_bool(),
                inclusive_start: start,
                inclusive_end: end,
            },
        ),
        kind => panic!("unknown decoration kind: {kind}"),
    };
    let from = serde_json::from_value(spec["from"].clone()).unwrap();
    let to = serde_json::from_value(spec["to"].clone()).unwrap();
    value.try_range(from..to).unwrap()
}

fn label(value: &Decor) -> &str {
    match value.kind() {
        DecorationKind::Mark(mark) => mark.class(),
        DecorationKind::Line(line) => line.class(),
        _ => value.widget_value().map_or("hidden", String::as_str),
    }
}

fn inspect(set: &DecorationSet<String>) -> Value {
    Value::Array(
        set.iter(0)
            .map(|range| {
                let value = &range.value;
                json!([
                    label(value),
                    range.from,
                    range.to,
                    value.start_side(),
                    value.end_side(),
                    value.map_mode() as u8,
                    value.is_point(),
                ])
            })
            .collect(),
    )
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[test]
fn unit_decoration_order_and_mapping_match_the_pin() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/utf16_view_decorations.jsonl")).unwrap();
    let source = text(&fixture["lines"]);
    let ranges = fixture["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(decoration)
        .collect::<Vec<_>>();
    assert_eq!(
        DecorationSet::new(&source, ranges.clone(), false).unwrap_err(),
        DecorationSetError::UnsortedRanges
    );
    let original = DecorationSet::new(&source, ranges, true).unwrap();
    assert_eq!(inspect(&original), fixture["ranges"]);
    for edit in fixture["edits"].as_array().unwrap() {
        let wire = edit["changes"].as_str().unwrap();
        let changes = ChangeSet::from_json(wire).unwrap();
        assert_eq!(changes.apply(&source).unwrap(), text(&edit["lines"]));
        assert_eq!(
            inspect(&original.map(&changes).unwrap()),
            edit["mapped"],
            "{wire}"
        );
        let mapped = original.map_desc(changes.desc()).unwrap();
        assert_eq!(inspect(&mapped), edit["mapped"], "{wire}");
        for range in mapped.iter(0) {
            let old = original
                .iter(0)
                .find(|old| label(&old.value) == label(&range.value))
                .unwrap();
            assert!(old.value.same_instance(&range.value));
        }
        assert_eq!(inspect(&original), fixture["ranges"]);
    }
}

#[test]
fn unit_decoration_set_checks_shapes_and_bounds() {
    let source = Text::from_lines(&[&[0xd83d, 0xde00, 0xd800]]).unwrap();
    let mark = Decor::mark(MarkDecoration::new("class"));
    let line = Decor::line(LineDecoration::new("line"));
    let widget = Decor::widget("widget".into(), WidgetSpec::default());
    let replacement = Decor::replace(None, ReplaceSpec::default());
    for invalid in [
        UnitRange::new(0, 0, mark.clone()),
        UnitRange::new(0, 4, mark.clone()),
        UnitRange::new(2, 1, mark.clone()),
        UnitRange::new(1, 2, line),
        UnitRange::new(1, 2, widget),
        UnitRange::new(1, 1, replacement),
    ] {
        assert_eq!(
            DecorationSet::new(&source, vec![invalid], false).unwrap_err(),
            DecorationSetError::InvalidRange
        );
    }
    let set = DecorationSet::new(&source, vec![mark.try_range(1..3).unwrap()], false).unwrap();
    assert_eq!(set.as_range_set().end(), 3);
    let too_short = ChangeSet::from_json("[2]").unwrap();
    assert_eq!(
        set.map_desc(too_short.desc()).unwrap_err(),
        EditError::InvalidRange
    );
}
