use codemirror_state::{
    EditError, MapMode,
    utf16::{self as unit, numeric as js},
};
use serde_json::Value;

fn row(kind: &str) -> Value {
    include_str!("fixtures/number_geometry.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|r| r["kind"] == kind)
        .unwrap()
}

#[test]
fn checked_transaction_accepts_converted_edit_but_not_fractional_editor_coordinates() {
    let r = row("bridge");
    let input = r["input"].as_str().unwrap();
    let field = unit::StateField::new(
        |_| Ok(0u32),
        |n, tr| Ok(n + u32::from(tr.transaction().doc_changed())),
    );
    let state = unit::EditorState::from_json_with_config(
        input,
        unit::StateConfig::new(&[124], true).with_field(&field),
    )
    .unwrap();
    let snapshot = js::StateSnapshot::from(&state);
    assert_eq!(snapshot.to_json().unwrap(), input);
    let restored = js::StateSnapshot::from_json(input, &[124], true)
        .unwrap()
        .to_checked()
        .unwrap();
    assert_eq!(restored.text(), state.text());
    assert_eq!(restored.selection(), state.selection());
    let wire = js::ChangeSet::from_json(r["changes"].as_str().unwrap()).unwrap();
    let checked = wire.to_checked().unwrap();
    let tr = state
        .prepare_transaction(&[unit::TransactionSpec {
            changes: Some(unit::TransactionChanges::Prepared(&checked)),
            ..Default::default()
        }])
        .unwrap();
    let end = tr.state().unwrap();
    assert_eq!(end.to_json(), r["end"]);
    assert_eq!(
        *end.field(&field.reader()).unwrap().unwrap() as u64,
        r["field"].as_u64().unwrap()
    );
    assert_eq!(
        snapshot
            .apply(&js::ChangeSet::from(&tr.plan().changes))
            .unwrap()
            .to_json()
            .unwrap(),
        r["end"]
    );
    let remote = tr
        .plan()
        .changes
        .desc()
        .map_pos_number(0.75, -1., MapMode::Simple)
        .unwrap()
        .unwrap();
    assert_eq!(
        remote,
        r["remote"].as_str().unwrap().parse::<f64>().unwrap()
    );
    assert!(
        js::EditorSelection::single(remote, remote)
            .to_checked()
            .is_err()
    );
}

#[test]
fn check_every_section_and_child_before_converting_not_only_the_total() {
    for wire in ["[0.5,0.5]", "[-1,2]", "[9007199254740992,1]"] {
        assert!(
            js::ChangeSet::from_json(wire)
                .unwrap()
                .to_checked()
                .is_err()
        );
    }
    assert!(
        js::ChangeDesc::from_json("[1,-1.5]")
            .unwrap()
            .to_checked()
            .is_err()
    );
    for wire in ["1e400", "-1", "0.5"] {
        let r = js::SelectionRange::from_json(&format!(r#"{{"anchor":{wire},"head":1}}"#)).unwrap();
        assert!(r.to_checked().is_err());
    }
    let lines = vec![&[97u16][..]; 80];
    let d = js::Text::from(unit::Text::from_lines(&lines).unwrap());
    let parts = d.children().unwrap();
    let start = d.replace(0., 0.5, &js::Text::default()).unwrap();
    let edited = start.replace(130., 130.5, &js::Text::default()).unwrap();
    assert_eq!(edited.length().fract(), 0.);
    assert!(edited.to_checked().is_err());
    let consistent = d.replace(0., 1., &js::Text::default()).unwrap();
    let native = consistent.to_checked().unwrap();
    assert_eq!(native.len() as f64, consistent.length());
    let children = native.children().unwrap();
    let numeric = consistent.children().unwrap();
    assert_eq!(children.len(), numeric.len());
    for (i, c) in children.iter().enumerate() {
        assert_eq!(c.to_lines(), numeric[i].to_lines());
        if parts.iter().any(|part| part.same_node(&numeric[i])) {
            assert!(js::Text::from(c.clone()).same_node(&numeric[i]));
        }
    }
}

#[test]
fn pinned_checked_boundaries_and_object_rules() {
    let r = row("boundaries");
    let head = r["field"].as_f64().unwrap();
    let field = js::StateField::new(
        |s| s.selection().main().unwrap().head(),
        |_, tr| tr.new_selection.main().unwrap().head(),
    );
    let doc = unit::Text::from_units(&[97, 98, 99, 100]).unwrap();
    let snapshot = js::StateSnapshot::new(
        doc.into(),
        js::EditorSelection::single(1.5, 1.5),
        &[],
        false,
    )
    .unwrap();
    let state = js::EditorState::new(snapshot, [(&field).into()]);
    let insert = unit::Text::from_units(&[120]).unwrap();
    let edit = js::ChangeSet::replace(4., 2.5, 2.5, insert.into()).unwrap();
    assert_eq!(
        state.update(&edit, None).unwrap().field(&field.reader()),
        Some(&head)
    );
    assert_eq!(
        js::SelectionRange::new(head, head).to_checked(),
        Err(EditError::InvalidRange)
    );
    // The pin can compose and rebase these sets. A checked OT caller cannot
    // obtain their geometry by rounding and then invoking normal editor OT.
    for k in ["rebase", "compose"] {
        assert!(
            js::ChangeSet::from_json(r[k].as_str().unwrap())
                .unwrap()
                .to_checked()
                .is_err()
        );
    }
    use unit::{ConfigObject as O, ConfigValue as V, combine_config_objects};
    let empty = O::default();
    let run = |a, rule| {
        combine_config_objects(
            &[
                O::from_entries([("x", a)]),
                O::from_entries([("x", V::Number(0.))]),
            ],
            &empty,
            &rule,
        )
    };
    for ((v, expected), tag) in [
        (V::Bool(true), "[object Boolean]"),
        (V::from("ab"), "[object String]"),
    ]
    .into_iter()
    .zip(r["wrappers"].as_array().unwrap())
    {
        assert_eq!(tag, expected);
        let V::Object(wrapper) = run(
            v.clone(),
            O::from_entries([("x", empty.get("constructor"))]),
        )
        .unwrap()
        .get("x") else {
            panic!("expected wrapper")
        };
        assert_eq!(wrapper.prototype(), v.boxed().prototype());
        assert_eq!(V::Object(wrapper).to_json().unwrap(), v.to_json().unwrap());
    }
    let obj = O::boxed_number(3.5);
    let rule = obj.clone().with_hidden_field(&[120], obj.get("toFixed"));
    assert_eq!(r["fixed"], "3.5");
    assert_eq!(
        run(V::Number(1.), rule).unwrap().get("x"),
        V::from(r["fixed"].as_str().unwrap())
    );
}
