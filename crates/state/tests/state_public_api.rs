use std::sync::{Arc, Mutex};

use codemirror_state::{self as byte, EffectMap, Range, RangeCursor, RangeValue, utf16 as unit};
use serde_json::{Value, json, value::RawValue};

fn fixture(key: &str) -> Value {
    serde_json::from_str::<Value>(include_str!("fixtures/state_public_api.json")).unwrap()[key]
        .take()
}

#[derive(Clone)]
struct Mark(usize);
impl RangeValue for Mark {}

fn trace(mut cursor: RangeCursor<'_, Mark>, steps: &[Option<usize>]) -> Value {
    let record =
        |c: &RangeCursor<'_, Mark>| c.current().map(|(rank, r)| [rank, r.from, r.to, r.value.0]);
    let mut rows = vec![record(&cursor)];
    for step in steps {
        match step {
            Some(pos) => cursor.goto(*pos),
            None => {
                cursor.next();
            }
        }
        rows.push(record(&cursor));
    }
    json!(rows)
}

#[test]
fn cursor_seeks_keep_heap_tie_order_and_source_ranks() {
    let row = fixture("cursor");
    let entries: Vec<Vec<[usize; 2]>> = serde_json::from_value(row["entries"].clone()).unwrap();
    let steps = serde_json::from_value::<Vec<_>>(row["steps"].clone()).unwrap();
    let mut byte_sets = Vec::new();
    let mut unit_sets = Vec::new();
    for (rank, entries) in entries.into_iter().enumerate() {
        let ranges: Vec<_> = entries
            .into_iter()
            .enumerate()
            .map(|(i, [a, b])| Range::new(a, b, Mark(rank * 10 + i)))
            .collect();
        byte_sets.push(byte::RangeSet::of(ranges.clone(), false).unwrap());
        unit_sets.push(unit::RangeSet::of(ranges, false).unwrap());
    }
    assert_eq!(
        trace(
            byte::RangeSet::iter_sets(&byte_sets.iter().collect::<Vec<_>>(), 0),
            &steps
        ),
        row["multi"]
    );
    assert_eq!(
        trace(
            unit::RangeSet::iter_sets(&unit_sets.iter().collect::<Vec<_>>(), 0),
            &steps
        ),
        row["multi"]
    );
    assert_eq!(trace(byte_sets[1].cursor(0), &steps), row["single"]);
    assert_eq!(trace(unit_sets[0].cursor(0), &steps), row["empty"]);
}

// Compare actual field and facet input addresses, not equal copies.
fn addresses(values: &[&u8]) -> Vec<usize> {
    values
        .iter()
        .map(|v| std::ptr::from_ref(*v).addr())
        .collect()
}
fn labels(addresses: &[usize], field: &u8) -> Value {
    json!(
        addresses
            .iter()
            .map(|&address| if address == std::ptr::from_ref(field).addr() {
                "field"
            } else {
                "added"
            })
            .collect::<Vec<_>>()
    )
}

#[test]
fn unit_field_input_and_stock_effect_types_are_observable() {
    let row = fixture("config");
    let field = unit::StateField::define_shared(
        |_| Ok(Arc::new(0)),
        |old, _| Ok(old.clone()),
        Default::default(),
    );
    let facet = unit::Facet::new(addresses);
    let slot = unit::Compartment::new();
    let base = unit::Extension::group([
        (&field).into(),
        facet.from_field_value(field.reader()),
        slot.of(unit::Extension::default()),
    ]);
    let added = facet.of(1);
    let state = unit::EditorState::new_with_extensions(
        unit::TextInput::Units(&[]),
        unit::EditorSelection::single(0, 0),
        base.clone(),
    )
    .unwrap();
    let observe = |s: &unit::EditorState| {
        labels(
            &s.facet(&facet).unwrap(),
            &s.field(&field.reader()).unwrap().unwrap(),
        )
    };
    assert_eq!(observe(&state), row["start"]);
    let effects = [
        added.clone().append(),
        unit::RECONFIGURE.of(base.clone()),
        slot.reconfigure(unit::Extension::default()),
        unit::APPEND_CONFIG.of(added.clone()),
    ];
    let tr = state
        .prepare_transaction(&[unit::TransactionSpec {
            effects: &effects,
            ..Default::default()
        }])
        .unwrap();
    assert_eq!(
        json!(
            tr.plan()
                .effects
                .iter()
                .map(|e| [
                    e.get(&unit::APPEND_CONFIG) == Some(&added),
                    e.get(&unit::RECONFIGURE) == Some(&base)
                ])
                .collect::<Vec<_>>()
        ),
        row["kinds"]
    );
    assert_eq!(tr.reconfigured().unwrap(), row["reconfigured"]);
    assert_eq!(observe(tr.state().unwrap()), row["end"]);
}

#[test]
fn byte_field_input_and_stock_effect_types_are_observable() {
    let row = fixture("config");
    let field = byte::StateField::define_shared(
        |_| Ok(Arc::new(0)),
        |old, _| Ok(old.clone()),
        Default::default(),
    );
    let facet = byte::Facet::new(addresses);
    let slot = byte::Compartment::new();
    let base = byte::Extension::group([
        field.extension(),
        facet.from_field_value(field.reader()),
        slot.of(byte::Extension::default()),
    ]);
    let added = facet.of(1);
    let mut state = byte::EditorState::with_extensions("", base.clone()).unwrap();
    let observe = |s: &byte::EditorState| {
        labels(
            &s.context().facet(&facet).unwrap(),
            &s.context().field(&field.reader()).unwrap().unwrap(),
        )
    };
    assert_eq!(observe(&state), row["start"]);
    let effects = [
        byte::APPEND_CONFIG.of(added.clone()),
        base.clone().reconfigure(),
        slot.reconfigure(byte::Extension::default()),
        added.clone().append(),
    ];
    let tr = byte::Transaction::default().with_effects(effects);
    assert_eq!(
        json!(
            tr.effects()
                .iter()
                .map(|e| [
                    e.get(&byte::APPEND_CONFIG)
                        .is_some_and(|x| x.same_identity(&added)),
                    e.get(&byte::RECONFIGURE)
                        .is_some_and(|x| x.same_identity(&base))
                ])
                .collect::<Vec<_>>()
        ),
        row["kinds"]
    );
    assert_eq!(state.has_reconfiguration(&tr), row["reconfigured"]);
    state.update(tr).unwrap();
    assert_eq!(observe(&state), row["end"]);
}

fn mapping(value: &usize, length: usize) -> EffectMap<usize> {
    match value {
        0 => EffectMap::Keep,
        1 => EffectMap::Replace(value + length),
        _ => EffectMap::Drop,
    }
}
fn raw(value: usize, result: EffectMap<usize>) -> Option<usize> {
    match result {
        EffectMap::Keep => Some(value),
        EffectMap::Replace(new) => Some(new),
        EffectMap::Drop => None,
    }
}
#[test]
fn type_mapping_and_effect_mapping_agree_on_keep_replace_and_drop() {
    let row = fixture("effects");
    let changes = unit::ChangeSet::from_json(r#"[1,[0,"X"],1]"#).unwrap();
    let ty = unit::StateEffectType::with_mapping_result(|v, d| mapping(v, d.new_length()));
    let effects = [0, 1, 2].map(|v| ty.of(v));
    assert_eq!(
        json!([0, 1, 2].map(|v| raw(v, ty.map_value(&v, unit::EffectMapping::Full(&changes))))),
        row["raw"]
    );
    let mapped = unit::StateEffect::map_all(&effects, changes.desc());
    assert_eq!(
        json!(
            mapped
                .iter()
                .zip(&effects)
                .map(|(a, b)| (a.get(&ty), a.same_value(b)))
                .collect::<Vec<_>>()
        ),
        row["mapped"]
    );
    let desc = byte::ChangeSet::single(byte::Change::new(1..1, "X"))
        .unwrap()
        .desc(2)
        .unwrap();
    let ty = byte::StateEffectType::with_mapping_result(|v, d| mapping(v, d.new_length()));
    let effects = [0, 1, 2].map(|v| ty.of(v));
    assert_eq!(
        json!([0, 1, 2].map(|v| raw(v, ty.map_value(&v, &desc)))),
        row["raw"]
    );
    let mapped = byte::StateEffect::map_all(&effects, &desc);
    assert_eq!(
        json!(
            mapped
                .iter()
                .zip(&effects)
                .map(|(a, b)| (a.get(&ty), a.same_value(b)))
                .collect::<Vec<_>>()
        ),
        row["mapped"]
    );
}

#[test]
fn utf16_field_index_names_control_callback_and_wire_order() {
    let row = fixture("json");
    let trace = Arc::new(Mutex::new(Vec::new()));
    let codecs: Vec<_> = [
        "tail",
        "4294967294",
        "01",
        "10",
        "0",
        "4294967295",
        "__proto__",
        "",
        "2",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, name)| {
        let key = if name.is_empty() {
            vec![0xd800]
        } else {
            name.encode_utf16().collect()
        };
        let enc = trace.clone();
        let dec = trace.clone();
        let field = unit::StateField::new(
            |_| panic!("missing JSON initializer"),
            |v: &usize, _| Ok(*v),
        );
        field.json_units(
            key,
            move |v, _| {
                enc.lock().unwrap().push(format!("encode{i}"));
                Ok(RawValue::from_string(v.to_string()).unwrap())
            },
            move |v, _| {
                dec.lock().unwrap().push(format!("decode{i}"));
                Ok(v.get().parse().unwrap())
            },
        )
    })
    .collect();
    let source = row["source"].as_str().unwrap();
    for root in [false, true] {
        trace.lock().unwrap().clear();
        let state = if root {
            unit::EditorState::from_json_with_extensions(source, Default::default(), &codecs)
        } else {
            unit::EditorState::from_json_with_fields(source, Default::default(), &codecs)
        }
        .unwrap();
        assert_eq!(state.to_json_with_fields(&codecs).unwrap(), row["wire"]);
        assert_eq!(json!(*trace.lock().unwrap()), row["order"]);
    }
}

#[test]
fn integral_json_numbers_are_offsets_regardless_of_spelling() {
    for case in fixture("numbers").as_array().unwrap() {
        let input = case[1].as_str().unwrap();
        let encoded = match case[0].as_str().unwrap() {
            "selection" => unit::EditorSelection::from_json(input).unwrap().to_json(),
            "state" => unit::EditorState::from_json(input).unwrap().to_json(),
            "changes" => unit::ChangeSet::from_json(input).unwrap().to_json(),
            "desc" => unit::ChangeDesc::from_json(input).unwrap().to_json(),
            _ => unreachable!(),
        };
        assert_eq!(encoded, case[2]);
    }
}

#[test]
fn standalone_state_changes_distinguish_a_set_from_a_group() {
    use unit::TransactionChanges::{Group, Prepared, Specs};
    let row = fixture("changes");
    let state = unit::EditorState::new_with_config(
        unit::TextInput::Units(&[97, 124, 0xd800, 98]),
        unit::EditorSelection::single(0, 0),
        unit::StateConfig::new(&[124], false),
    )
    .unwrap();
    let prepared = unit::ChangeSet::from_json(&row["prepared"].to_string()).unwrap();
    let mixed = state
        .changes_from_spec(Group(&[
            Group(&[Prepared(&prepared)]),
            Group(&[Specs(&[unit::ChangeSpec {
                range: 3..3,
                insert: unit::TextInput::Units(&[124, 33]),
            }])]),
        ]))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&mixed.to_json()).unwrap(),
        row["mixed"]
    );
    assert_eq!(mixed.apply(state.text()).unwrap().to_json(), row["lines"]);
    let wrong = unit::ChangeSet::of(7, []).unwrap();
    assert_eq!(
        state.changes_from_spec(Prepared(&wrong)).unwrap().length(),
        row["direct"]
    );
    assert_eq!(
        state.changes_from_spec(Group(&[Prepared(&wrong)]))
            == Err(byte::EditError::MismatchedLength),
        row["rejected"]
    );
}
