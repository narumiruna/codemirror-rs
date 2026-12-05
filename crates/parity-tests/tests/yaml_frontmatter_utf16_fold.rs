use codemirror_rs::{
    language::{
        lezer::{LrUnitFold, UNIT_FOLD},
        utf16::foldable,
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::{JsonLanguage, XmlLanguage, json_language, xml_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

fn rows() -> BTreeMap<String, Value> {
    include_str!("fixtures/yaml_frontmatter_utf16_fold.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            (row["name"].as_str().unwrap().to_owned(), row)
        })
        .collect()
}

fn text(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn wrapper(body: XmlLanguage) -> Extension {
    YamlUnitFrontmatterLanguage::new(move |source| body.parse_utf16(source)).extension()
}

fn json_wrapper(body: JsonLanguage) -> Extension {
    YamlUnitFrontmatterLanguage::new(move |source| {
        body.parse_utf16(&Text::from_lines(&[source]).unwrap())
    })
    .extension()
}

fn fresh(row: &Value, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(&text(row)),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn verify(state: &EditorState, row: &Value, failures: &mut Vec<String>) {
    assert_eq!(
        state.text().to_units(),
        text(row).to_units(),
        "{} units",
        row["name"]
    );
    let queries: Vec<[usize; 2]> = serde_json::from_value(row["queries"].clone()).unwrap();
    let expected: Vec<Option<[usize; 2]>> = serde_json::from_value(row["folds"].clone()).unwrap();
    assert_eq!(queries.len(), expected.len());
    for ([from, to], expected) in queries.into_iter().zip(expected) {
        let got = foldable(state, from..to).map(|range| [range.start, range.end]);
        if got != expected {
            failures.push(format!(
                "{} at {from}..{to}: got {got:?}, pinned {expected:?}",
                row["name"]
            ));
        }
    }
    assert_eq!(foldable(state, 0..(state.text().len() + 1)), None);
    let from = 2;
    let to = 1;
    assert_eq!(foldable(state, from..to), None);
}

#[test]
fn mounted_fold_matches_pinned_stock_and_empty_mounts() {
    let rows = rows();
    let mut failures = Vec::new();
    for name in ["stock", "body-only", "empty-header", "empty-body"] {
        let state = fresh(&rows[name], wrapper(xml_language().clone()));
        verify(&state, &rows[name], &mut failures);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn mounted_json_uses_stock_and_configured_lr_folds() {
    let rows = rows();
    let slot = Compartment::new();
    let stock = fresh(
        &rows["json-body"],
        slot.of(json_wrapper(json_language().clone())),
    );
    let array_fold: LrUnitFold = Arc::new(|node, _| {
        Some(node.children().next()?.range().end..node.children().next_back()?.range().start + 1)
    });
    let configured =
        json_language().with_node_props(&[UNIT_FOLD.add(move |row| match row.name() {
            "Array" => Some(Some(array_fold.clone())),
            "Object" => Some(None),
            _ => None,
        })]);
    let mut plan = TransactionPlan::new(ChangeSet::of(stock.text().len(), []).unwrap());
    plan.effects
        .push(slot.reconfigure(json_wrapper(configured)));
    let replacement = plan.apply(&stock).unwrap().state;
    let unfinished = fresh(
        &rows["json-unfinished"],
        json_wrapper(json_language().clone()),
    );
    let mut failures = Vec::new();
    for (name, state) in [
        ("json-body", &stock),
        ("json-configured", &replacement),
        ("json-retained", &stock),
        ("json-unfinished", &unfinished),
    ] {
        verify(state, &rows[name], &mut failures);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn mounted_fold_uses_absolute_nodes_and_retains_prior_snapshots() {
    let rows = rows();
    let mut failures = Vec::new();
    let slot = Compartment::new();
    let higher = Compartment::new();
    let initial = fresh(
        &rows["stock"],
        Extension::group([
            slot.of(wrapper(xml_language().clone())),
            higher
                .of(Extension::default())
                .with_precedence(Precedence::High),
        ]),
    );
    let retained_tree = yaml_frontmatter_syntax_utf16(&initial).unwrap().unwrap();
    let callback: LrUnitFold = Arc::new(|node, state| {
        let open = node
            .children()
            .next()
            .filter(|child| child.name() == "OpenTag")?;
        let close = node
            .children()
            .next_back()
            .filter(|child| child.name() == "CloseTag")?;
        assert_eq!(
            state
                .slice_doc(open.range().start..open.range().start + 1)
                .unwrap(),
            [b'<' as u16]
        );
        assert_eq!(node.range().start, open.range().start);
        Some(open.range().end..close.range().start + 2)
    });
    let configured = xml_language().with_node_props(&[
        UNIT_FOLD.add(move |row| (row.name() == "Element").then(|| Some(callback.clone())))
    ]);
    let disabled = xml_language()
        .with_node_props(&[UNIT_FOLD.add(|row| (row.name() == "Element").then_some(None))]);
    let reconfigure = |state: &EditorState, slot: &Compartment, extension| {
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
        plan.effects.push(slot.reconfigure(extension));
        plan.apply(state).unwrap().state
    };
    let replacement = reconfigure(&initial, &slot, wrapper(configured));
    verify(&replacement, &rows["configured"], &mut failures);
    let at = replacement.text().line(9).unwrap().range.end;
    let insert = replacement.to_text(&[0xd83e, 0xdd80, 0xd800]).unwrap();
    let changes = ChangeSet::of(replacement.text().len(), [Change::new(at..at, insert)]).unwrap();
    let shifted = replacement.update(&changes, None).unwrap().state;
    verify(&shifted, &rows["shifted"], &mut failures);
    let removed = reconfigure(&shifted, &slot, wrapper(disabled.clone()));
    verify(&removed, &rows["removed"], &mut failures);
    let shadowed = reconfigure(&removed, &higher, disabled.utf16_extension());
    assert!(yaml_frontmatter_syntax_utf16(&shadowed).unwrap().is_none());
    verify(&shadowed, &rows["shadowed"], &mut failures);
    let restored = reconfigure(&shadowed, &higher, Extension::default());
    verify(&restored, &rows["restored"], &mut failures);
    verify(&initial, &rows["retained-stock"], &mut failures);
    verify(&replacement, &rows["retained-configured"], &mut failures);
    assert!(Arc::ptr_eq(
        &retained_tree,
        &yaml_frontmatter_syntax_utf16(&initial).unwrap().unwrap()
    ));
    let header = retained_tree.header.as_ref().unwrap();
    assert_eq!(header.tree.root().range(), 0..83);
    assert!(header.tree.root_at(usize::MAX).is_none());
    assert_eq!(
        retained_tree.body.as_ref().unwrap().tree.root().range(),
        0..66
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
