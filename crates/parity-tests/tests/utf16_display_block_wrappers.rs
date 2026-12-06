use codemirror_rs::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput, UnitRange,
    view::{
        decorations::{Decoration, DecorationSet, ReplaceSpec, WidgetSpec},
        display::{
            DisplayBlockKind, plan_display,
            wrappers::{BLOCK_WRAPPERS, BlockWrapper, BlockWrapperSet, plan_block_wrappers},
        },
    },
};
use serde_json::{Value, json};

#[test]
fn cold_block_wrapper_nesting_matches_the_pinned_view_in_units() {
    for input in include_str!("fixtures/utf16_display_block_wrappers.jsonl").lines() {
        let row: Value = serde_json::from_str(input).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let extensions = row["sets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|set| {
                let ranges = set
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|range| {
                        let wrapper = BlockWrapper::new(range[2].as_str().unwrap())
                            .with_attributes(serde_json::from_value(range[3].clone()).unwrap())
                            .with_rank(range[4].as_i64().unwrap() as i32);
                        UnitRange::new(at(&range[0]), at(&range[1]), wrapper)
                    })
                    .collect();
                BLOCK_WRAPPERS.of(BlockWrapperSet::new(&text, ranges, true).unwrap())
            })
            .collect::<Vec<_>>();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group(extensions),
        )
        .unwrap();
        let points = row["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|point| {
                let kind = point[0].as_str().unwrap();
                let deco = if kind == "widget" {
                    Decoration::widget(
                        (),
                        WidgetSpec {
                            block: true,
                            side: point[3].as_i64().unwrap() as i32,
                            ..Default::default()
                        },
                    )
                } else {
                    Decoration::replace(
                        None,
                        ReplaceSpec {
                            block: kind == "replace",
                            ..Default::default()
                        },
                    )
                };
                UnitRange::new(at(&point[1]), at(&point[2]), deco)
            })
            .collect();
        let decorations = DecorationSet::new(&text, points, true).unwrap();
        let blocks = plan_display(&text, &[decorations]).unwrap();
        let actual = blocks
            .iter()
            .map(|block| {
                json!([
                    block.range.start,
                    block.range.end,
                    block.break_after,
                    matches!(block.kind, DisplayBlockKind::Line(_))
                ])
            })
            .collect::<Vec<_>>();
        assert_eq!(json!(actual), row["blocks"], "{}: blocks", row["name"]);
        let wrappers = state.facet(&BLOCK_WRAPPERS).unwrap();
        let fragments = plan_block_wrappers(&text, &wrappers, &blocks).unwrap();
        let actual = fragments
            .iter()
            .map(|wrap| {
                json!([
                    wrap.blocks.start,
                    wrap.blocks.end,
                    wrap.wrapper.tag_name(),
                    wrap.wrapper.attributes(),
                    wrap.parent
                ])
            })
            .collect::<Vec<_>>();
        assert_eq!(json!(actual), row["wrappers"], "{}: wrappers", row["name"]);
    }
}

#[test]
fn mapped_wrapper_edges_remain_in_exact_units() {
    let text = Text::from_lines(&[&[0xd83d, 0xde00], &[65]]).unwrap();
    let wrapper = BlockWrapperSet::new(
        &text,
        vec![UnitRange::new(3, 3, BlockWrapper::new("section"))],
        false,
    )
    .unwrap();
    let edit = ChangeSet::of(
        text.len(),
        [Change::new(1..1, Text::from_units(&[33]).unwrap())],
    )
    .unwrap();
    let mapped = wrapper.map_desc(edit.desc()).unwrap();
    let doc = edit.apply(&text).unwrap();
    let blocks = plan_display::<()>(&doc, &[]).unwrap();
    let wraps = plan_block_wrappers(&doc, &[mapped], &blocks).unwrap();
    assert_eq!(wraps.len(), 1);
    assert_eq!(wraps[0].blocks, 1..2);
    assert_eq!(blocks[1].range, 4..5);
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}
