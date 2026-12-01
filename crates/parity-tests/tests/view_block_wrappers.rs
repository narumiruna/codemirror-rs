use codemirror_rs::{
    Change, ChangeSet, EditError, EditorState, Extension, RangeValue, StateField, Text,
    Transaction,
    view::decorations::{
        BLOCK_WRAPPERS, BlockWrapper, BlockWrapperSet, DecorationSetError, block_wrappers_at,
    },
};
use serde_json::{Value, json};

fn pos(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn wrapper_ranges_and_projection_match_pinned_chromium() {
    let mut rows = include_str!("fixtures/view_block_wrappers.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    let doc = setup["doc"].as_str().unwrap();
    let text = Text::new(doc);
    let mut extensions = Vec::new();
    for set in setup["sets"].as_array().unwrap() {
        let ranges = set.as_array().unwrap().iter().map(|row| {
            let mut wrapper = BlockWrapper::new(row["tag"].as_str().unwrap())
                .with_attributes(serde_json::from_value(row["attributes"].clone()).unwrap());
            if let Some(rank) = row["inputRank"].as_i64() {
                wrapper = wrapper.with_rank(rank.try_into().unwrap());
            }
            assert_eq!(json!(wrapper.rank()), row["rank"]);
            wrapper.range(pos(&row["from"]), pos(&row["to"]))
        });
        let set = BlockWrapperSet::new(&text, ranges.collect(), false).unwrap();
        let field = StateField::new(
            move |_| Ok(set.clone()),
            |set, update| Ok(set.map(update.transaction().changes())),
        );
        extensions.extend([
            field.extension(),
            BLOCK_WRAPPERS.from_field(field, Clone::clone),
        ]);
    }
    let mut state = EditorState::with_extensions(doc, Extension::group(extensions)).unwrap();
    let mut blocks = 0;
    for row in rows {
        let edit = &row["edit"];
        if !edit.is_null() {
            let changes = ChangeSet::single(Change::new(
                pos(&edit["from"])..pos(&edit["to"]),
                edit["insert"].as_str().unwrap(),
            ))
            .unwrap();
            state.update(Transaction::new(changes)).unwrap();
        }
        assert_eq!(state.text().as_str(), row["doc"].as_str().unwrap());
        let sets = state.context().facet(&BLOCK_WRAPPERS).unwrap();
        let ranges: Vec<Vec<Value>> = sets
            .iter()
            .map(|set| {
                set.iter(0)
                    .map(|range| {
                        json!([
                            range.value.attributes()["data-wrapper"],
                            range.from,
                            range.to
                        ])
                    })
                    .collect()
            })
            .collect();
        assert_eq!(json!(ranges), row["sets"], "{}", row["name"]);
        for block in row["blocks"].as_array().unwrap() {
            blocks += 1;
            let at = pos(&block["at"]);
            let wrappers: Vec<Value> = block_wrappers_at(state.text(), &sets, at)
                .unwrap()
                .into_iter()
                .map(|range| json!({"tag": range.value.tag_name(), "attributes": range.value.attributes()}))
                .collect();
            assert_eq!(
                json!(wrappers),
                block["wrappers"],
                "{} at {at} ({})",
                row["name"],
                block["widget"]
            );
        }
    }
    assert_eq!(blocks, 17);
}

#[test]
fn validates_native_positions_and_distinguishes_drawing_equality_from_rank() {
    let text = Text::new("a😀z");
    let wrapper = BlockWrapper::new("section");
    let ranked = wrapper.clone().with_rank(2);
    assert!(RangeValue::eq(&wrapper, &ranked));
    assert!(!RangeValue::eq(&wrapper, &BlockWrapper::new("div")));
    let attr = wrapper
        .clone()
        .with_attributes([("class".into(), "group".into())].into());
    assert!(!RangeValue::eq(&wrapper, &attr));
    for (from, to) in [(2, 5), (1, 3), (5, 1), (5, 7)] {
        assert_eq!(
            BlockWrapperSet::new(&text, vec![wrapper.clone().range(from, to)], false).unwrap_err(),
            DecorationSetError::InvalidRange
        );
    }
    let ranges = vec![attr.range(5, 5), ranked.range(1, 5)];
    assert_eq!(
        BlockWrapperSet::new(&text, ranges.clone(), false).unwrap_err(),
        DecorationSetError::UnsortedRanges
    );
    let sets = [BlockWrapperSet::new(&text, ranges, true).unwrap()];
    assert!(matches!(
        block_wrappers_at(&text, &sets, 2),
        Err(EditError::InvalidRange)
    ));
    assert_eq!(block_wrappers_at(&text, &sets, 1).unwrap().len(), 1);
    assert_eq!(block_wrappers_at(&text, &sets, 5).unwrap().len(), 2);
    assert!(block_wrappers_at(&text, &sets, 6).unwrap().is_empty());

    let changes = ChangeSet::single(Change::new(5..5, "é")).unwrap();
    let desc = changes.desc(text.len()).unwrap();
    let mapped = sets[0].map(&changes);
    let by_length = sets[0].map_desc(&desc).unwrap();
    assert_eq!(
        by_length.iter(0).collect::<Vec<_>>(),
        mapped.iter(0).collect::<Vec<_>>()
    );
    assert_eq!(
        mapped
            .iter(0)
            .map(|range| (range.from, range.to))
            .collect::<Vec<_>>(),
        [(1, 5), (5, 5)]
    );
}
