use codemirror_rs::utf16::{
    Text, UnitRange,
    view::{
        decorations::{
            Decoration, DecorationSet, LineDecoration, MarkDecoration, ReplaceSpec, WidgetSpec,
        },
        display::{DisplayBlock, DisplayBlockKind, DisplayRun, plan_display},
    },
};
use serde_json::{Value, json};

fn range(input: &Value) -> UnitRange<Decoration<String>> {
    let offset = |i: usize| input[i].as_u64().unwrap().try_into().unwrap();
    let id = input[3].as_str().map(str::to_owned);
    let spec = &input[4];
    let block = spec["block"].as_bool().unwrap_or(false);
    let decoration = match input[0].as_str().unwrap() {
        "mark" => Decoration::mark(MarkDecoration::new(id.unwrap())),
        "line" => Decoration::line(LineDecoration::new(id.unwrap())),
        "widget" => Decoration::widget(
            id.unwrap(),
            WidgetSpec {
                side: spec["side"].as_i64().unwrap_or(0).try_into().unwrap(),
                block,
                inline_order: spec["inlineOrder"].as_bool().unwrap_or(false),
            },
        ),
        "replace" => Decoration::replace(
            id,
            ReplaceSpec {
                block,
                inclusive: spec["inclusive"].as_bool(),
                inclusive_start: spec["inclusiveStart"].as_bool(),
                inclusive_end: spec["inclusiveEnd"].as_bool(),
            },
        ),
        kind => panic!("unknown decoration {kind}"),
    };
    decoration.try_range(offset(1)..offset(2)).unwrap()
}

fn snapshot(blocks: &[DisplayBlock<String>]) -> Vec<Value> {
    blocks
        .iter()
        .map(|block| {
            let (kind, content) = match &block.kind {
                DisplayBlockKind::Line(runs) => (
                    "line",
                    Value::Array(
                        runs.iter()
                            .map(|run| match run {
                                DisplayRun::Text(range) => json!(["text", range.start, range.end]),
                                DisplayRun::Widget { range, decoration } => {
                                    json!([
                                        "widget",
                                        range.start,
                                        range.end,
                                        decoration.widget_value()
                                    ])
                                }
                            })
                            .collect(),
                    ),
                ),
                DisplayBlockKind::Widget(decoration) => {
                    ("widget", json!(decoration.widget_value()))
                }
            };
            json!([
                kind,
                block.range.start,
                block.range.end,
                block.break_after,
                content
            ])
        })
        .collect()
}

#[test]
fn native_display_blocks_match_the_pinned_browser_tile_tree() {
    let fixture = include_str!("fixtures/utf16_view_display.jsonl");
    assert_eq!(fixture.lines().count(), 11);
    for line in fixture.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let sets: Vec<_> = row["sets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|set| {
                DecorationSet::new(
                    &text,
                    set.as_array().unwrap().iter().map(range).collect(),
                    true,
                )
                .unwrap()
            })
            .collect();
        let actual = plan_display(&text, &sets).unwrap();
        assert_eq!(json!(snapshot(&actual)), row["blocks"], "{}", row["name"]);
    }
}
