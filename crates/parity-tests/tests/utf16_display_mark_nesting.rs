use codemirror_rs::utf16::{
    Text, UnitRange,
    view::{
        decorations::{
            Decoration, DecorationSet, LineDecoration, MarkDecoration, ReplaceSpec, WidgetSpec,
        },
        display::{
            DisplayBlockKind, DisplayRun, plan_display_with_line_classes,
            plan_display_with_mark_nesting,
        },
    },
};
use serde_json::{Value, json};

#[test]
fn typed_marks_follow_the_pinned_cold_display_nesting() {
    for input in include_str!("fixtures/utf16_display_mark_nesting.jsonl").lines() {
        let row: Value = serde_json::from_str(input).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let sets: Vec<_> = row["sets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|set| {
                DecorationSet::new(
                    &text,
                    set.as_array().unwrap().iter().map(decode).collect(),
                    true,
                )
                .unwrap()
            })
            .collect();
        let got = plan_display_with_mark_nesting(&text, &sets).unwrap();
        let blocks: Vec<_> =
            got.blocks()
                .iter()
                .map(|block| {
                    let range = [block.range.start, block.range.end];
                    let break_after = block.break_after;
                    match &block.kind {
                        DisplayBlockKind::Widget(decoration) => {
                            json!(["block", range, break_after, decoration.widget_value()])
                        }
                        DisplayBlockKind::Line(runs) => {
                            let encoded: Vec<_> =
                                runs.iter()
                                    .map(|run| match run {
                                        DisplayRun::Text(range) => {
                                            json!(["text", [range.start, range.end]])
                                        }
                                        DisplayRun::Widget { range, decoration } => {
                                            assert!(sets.iter().any(|set| set.iter(0).any(
                                                |source| source.value.same_instance(decoration)
                                            )));
                                            json!([
                                                "widget",
                                                [range.start, range.end],
                                                decoration.widget_value()
                                            ])
                                        }
                                    })
                                    .collect();
                            json!(["line", range, break_after, encoded])
                        }
                    }
                })
                .collect();
        let marks: Vec<_> = got
            .marks()
            .iter()
            .map(|mark| {
                json!([
                    mark.block_index,
                    mark.runs.start,
                    mark.runs.end,
                    mark.class,
                    mark.parent
                ])
            })
            .collect();
        assert_eq!(json!(blocks), row["blocks"], "{}: blocks", row["name"]);
        assert_eq!(json!(marks), row["marks"], "{}: marks", row["name"]);
        let classes_only = plan_display_with_line_classes(&text, &sets).unwrap();
        assert!(classes_only.marks().is_empty());
        for index in 0..got.blocks().len() {
            assert_eq!(got.line_classes(index), classes_only.line_classes(index));
        }
    }
}

fn decode(row: &Value) -> UnitRange<Decoration<String>> {
    let kind = row[0].as_str().unwrap();
    let from = row[1].as_u64().unwrap() as usize;
    let to = row[2].as_u64().unwrap() as usize;
    let class = row[3].as_str().unwrap();
    let value = match kind {
        "mark" => Decoration::mark(
            MarkDecoration::new(class)
                .with_inclusive_edges(row[4].as_bool().unwrap(), row[5].as_bool().unwrap()),
        ),
        "line" => Decoration::line(LineDecoration::new(class)),
        "widget" => Decoration::widget(
            class.into(),
            WidgetSpec {
                side: row[4].as_i64().unwrap() as i32,
                ..Default::default()
            },
        ),
        "block" | "replace" => Decoration::replace(
            (!class.is_empty()).then(|| class.into()),
            ReplaceSpec {
                block: kind == "block",
                ..Default::default()
            },
        ),
        other => panic!("unexpected decoration {other}"),
    };
    UnitRange::new(from, to, value)
}
