use std::{ops::Range, sync::Arc};

use codemirror_languages::language::{
    lezer::{LANGUAGE_DATA, LanguageFacet, LrUnitFold, NodeProp, SyntaxTree, UNIT_FOLD},
    sql::{SqlDialect, sql_syntax_utf16},
    utf16::foldable,
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec},
};
use serde_json::{Value, json};

fn nodes(tree: &SyntaxTree, marker: &NodeProp<&'static str>) -> Value {
    let mut result = Vec::new();
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        let span = node.range();
        result.push(json!([
            node.term(),
            span.start,
            span.end,
            node.prop(marker)
        ]));
        pending.extend(node.children().rev());
    }
    json!(result)
}

#[test]
fn configured_sql_rows_drive_direct_and_mounted_parsing_and_editor_services() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/sql_configured_rows.json")).unwrap();
    let stock = SqlDialect::PostgreSql.language();
    let other = LanguageFacet::new(None);
    let marker = NodeProp::new();
    let fold: LrUnitFold = Arc::new(|node, _| Some(node.range().start + 1..node.range().end));
    let marked = stock.with_node_props(&[
        marker.add(|n| match n.name() {
            "Keyword" => Some("word"),
            "Statement" => Some("statement"),
            _ => None,
        }),
        LANGUAGE_DATA.add({
            let other = other.clone();
            move |n| n.is_top().then(|| Some(other.clone()))
        }),
        UNIT_FOLD.add(move |n| (n.name() == "Statement").then(|| Some(fold.clone()))),
    ]);
    let no_data = marked.with_node_props(&[LANGUAGE_DATA.add(|n| n.is_top().then_some(None))]);
    let slot = Compartment::new();
    let units: Vec<_> = pin["source"].as_str().unwrap().encode_utf16().collect();
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(stock.utf16_extension(false)),
            stock
                .utf16_data_facet()
                .of_utf16(LanguageData::default().with("scope", "sql")),
            other.of_utf16(LanguageData::default().with("scope", "custom")),
        ]),
    )
    .unwrap();
    let original = state.clone();
    for (name, language) in [
        ("stock", stock),
        ("marked", &marked),
        ("removed", &no_data),
        ("restored", stock),
    ] {
        let expected = &pin[name];
        assert!(language.utf16_data_facet() == stock.utf16_data_facet());
        let types: Vec<_> = language
            .node_types()
            .zip(stock.node_types())
            .map(|(n, base)| json!([n.term(), n.name(), n.id() == base.id(), n.prop(&marker)]))
            .collect();
        assert_eq!(json!(types), expected["types"], "{name}");
        state = state
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(language.utf16_extension(false))],
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        assert_eq!(
            nodes(sql_syntax_utf16(&state).unwrap().unwrap().tree(), &marker),
            expected["nodes"]
        );
        for strict in [false, true] {
            assert_eq!(
                nodes(&language.parse_utf16(&units, strict).unwrap(), &marker),
                expected["nodes"]
            );
        }
        let span = foldable(&state, state.text().line(1).unwrap().range).map(|r| [r.start, r.end]);
        assert_eq!(json!(span), expected["fold"]);
        assert_eq!(
            json!(
                state
                    .language_data_at::<&str>("scope", 8, Assoc::After)
                    .unwrap()
            ),
            expected["scope"]
        );
    }
    assert_eq!(
        nodes(
            sql_syntax_utf16(&original).unwrap().unwrap().tree(),
            &marker
        ),
        pin["stock"]["nodes"]
    );

    let mount = &pin["mount"];
    let ranges: Vec<_> = serde_json::from_value::<Vec<[usize; 2]>>(mount["selected"].clone())
        .unwrap()
        .into_iter()
        .map(|[start, end]| Range { start, end })
        .collect();
    let input: Vec<_> = mount["source"].as_str().unwrap().encode_utf16().collect();
    for strict in [true, false] {
        let tree = marked.parse_utf16_ranges(&input, &ranges, strict).unwrap();
        assert_eq!(nodes(&tree, &marker), mount["nodes"]);
    }
}
