use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use codemirror_state::{Range, RangeValue, utf16::*};
use serde_json::{Value, json};

fn fixture(key: &str) -> Value {
    serde_json::from_str::<Value>(include_str!("fixtures/utf16_state_audit.json")).unwrap()[key]
        .take()
}

#[test]
fn field_comparator_invalidates_a_provider_even_when_the_field_keeps_its_identity() {
    let dirty = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let field = StateField::define_shared(
        |_| Ok(Arc::new(Arc::new(0u8))),
        |v, _| Ok(v.clone()),
        StateFieldOptions::default().compare({
            let dirty = dirty.clone();
            let calls = calls.clone();
            move |a, b| {
                let dirty = dirty.load(Relaxed);
                calls
                    .lock()
                    .unwrap()
                    .push(json!(["compare", Arc::ptr_eq(a, b), dirty]));
                !dirty
            }
        }),
    );
    let slot = Compartment::new();
    let facet = Facet::collect_with(|opts| opts.compare_input(Arc::ptr_eq));
    let project = facet.from_field(field.reader(), {
        let calls = calls.clone();
        move |v| {
            calls.lock().unwrap().push(json!(["project"]));
            v.clone()
        }
    });
    let initial = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        Extension::group([(&field).into(), slot.of(project.clone())]),
    )
    .unwrap();
    let observe = |s: &EditorState| {
        json!([
            std::mem::take(&mut *calls.lock().unwrap()),
            Arc::ptr_eq(
                &s.field(&field).unwrap().unwrap(),
                &initial.field(&field).unwrap().unwrap()
            ),
            Arc::ptr_eq(&s.facet(&facet).unwrap(), &initial.facet(&facet).unwrap()),
            s.facet(&facet).unwrap().len()
        ])
    };
    let mut state = initial.clone();
    let mut rows = vec![observe(&state)];
    for (flag, content) in [
        (false, None),
        (true, None),
        (true, Some(project.clone())),
        (true, Some(Extension::default())),
        (false, Some(project)),
    ] {
        dirty.store(flag, Relaxed);
        let effects: Vec<_> = content.into_iter().map(|c| slot.reconfigure(c)).collect();
        state = state
            .prepare_transaction(&[TransactionSpec {
                effects: &effects,
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        rows.push(observe(&state));
    }
    assert_eq!(json!(rows), fixture("field"));
}

struct Marker(Option<u8>);
impl RangeValue for Marker {
    fn is_point(&self) -> bool {
        self.0.is_some()
    }
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

#[test]
fn range_equality_uses_the_pinned_default_end() {
    for row in fixture("eq").as_array().unwrap() {
        let pos = row[0].as_u64().unwrap() as usize;
        let [a, b] = [0, 1]
            .map(|id| RangeSet::of(vec![Range::new(pos, pos, Marker(Some(id)))], false).unwrap());
        assert_eq!(RangeSet::eq(&[&a], &[&b], 0, None), row[1], "{pos}");
        assert_eq!(RangeSet::eq(&[&a], &[&b], 0, Some(pos - 1)), row[2]);
        let mark = RangeSet::of(vec![Range::new(0, 1, Marker(None))], false).unwrap();
        assert_eq!(RangeSet::eq(&[&mark], &[&a], 0, None), row[3]);
        assert_eq!(RangeSet::eq(&[&a], &[&mark], 0, None), row[4]);
    }
}

#[cfg(target_pointer_width = "64")]
#[test]
fn integral_wire_tokens_round_as_json_numbers_before_conversion_to_offsets() {
    for row in fixture("numbers").as_array().unwrap() {
        let n = row[0].as_str().unwrap();
        let changes = ChangeSet::from_json(&format!("[{n}]")).unwrap();
        assert_eq!(changes.to_json(), row[1]);
        let desc = ChangeDesc::from_json(&format!("[{n},-1]")).unwrap();
        assert_eq!(desc.to_json(), row[2]);
        let selection = EditorSelection::from_json(&format!(
            r#"{{"ranges":[{{"anchor":{n},"head":0}}],"main":0}}"#
        ))
        .unwrap();
        assert_eq!(selection.to_json(), row[3]);
    }
}

#[test]
fn first_user_event_label_keeps_every_unit() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let key = codemirror_state::Transaction::user_event_annotation();
    let units = |v: &Value| serde_json::from_value::<Vec<u16>>(v.clone()).unwrap();
    for row in fixture("events").as_array().unwrap() {
        let label = units(&row[2]);
        let annotations =
            [0, 1].map(|i| codemirror_state::Annotation::user_event_units(&units(&row[i])));
        let tx = state
            .prepare_transaction(&[TransactionSpec {
                annotations: &annotations,
                ..Default::default()
            }])
            .unwrap();
        assert_eq!(tx.plan().user_event_units().unwrap().as_ref(), label);
        assert_eq!(
            tx.plan().annotation(key).cloned(),
            String::from_utf16(&label).ok()
        );
        for probe in row[3].as_array().unwrap() {
            let name = units(&probe[0]);
            assert_eq!(tx.plan().is_user_event_units(&name), probe[1]);
            if let Ok(name) = String::from_utf16(&name) {
                assert_eq!(tx.plan().is_user_event(&name), probe[1]);
            }
        }
        let tx = tx.apply().unwrap();
        assert_eq!(tx.annotation(key).cloned(), String::from_utf16(&label).ok());
        assert_eq!(tx.user_event_units().unwrap().as_ref(), label);
        assert_eq!(tx.is_user_event_units(&label), !label.is_empty());
        assert_eq!(tx.is_user_event("input"), !label.is_empty());
    }
}

#[test]
fn an_omitted_field_is_not_json_null() {
    let field = StateField::new(|_| Ok(0u8), |v, _| Ok(*v + 1));
    let codecs = [field.json_optional_units(
        [0xd800],
        |v, _| Ok((*v != 0).then(|| serde_json::value::RawValue::NULL.to_owned())),
        |raw, _| {
            assert_eq!(raw.get(), "null");
            Ok(7)
        },
    )];
    let root: Extension = (&field).into();
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&[0xdc00]),
        EditorSelection::single(0, 0),
        root.clone(),
    )
    .unwrap();
    for expected in fixture("optional").as_array().unwrap() {
        let wire = state.to_json_with_fields(&codecs).unwrap();
        let restore = |ext| {
            EditorState::from_json_with_extensions(&wire, ext, &codecs)
                .unwrap()
                .field(&field)
                .unwrap()
                .map(|v| *v)
        };
        assert_eq!(
            json!([wire, restore(root.clone()), restore(Extension::default())]),
            *expected
        );
        state = state
            .prepare_transaction(&[])
            .unwrap()
            .apply()
            .unwrap()
            .state;
    }
}

#[test]
fn ranged_cursors_keep_stored_breaks_distinct_at_logical_child_seams() {
    let pattern: &[&[u16]] = &[
        &[],
        &[0xd800],
        &[120, 10, 121],
        &[0xdc00, 65],
        &[0xd83d, 0xde00],
    ];
    let doc = Text::from_lines(&(0..97).map(|i| pattern[i % 5]).collect::<Vec<_>>()).unwrap();
    for row in fixture("cursors").as_array().unwrap() {
        let mut cursor = doc.cursor_range_signed(
            row[0].as_i64().unwrap() as isize,
            row[1].as_i64().unwrap() as isize,
        );
        let rows: Vec<_> = row[2]
            .as_array()
            .unwrap()
            .iter()
            .map(|skip| {
                cursor.next_with_skip(skip.as_i64().unwrap() as isize);
                json!([
                    cursor.done(),
                    cursor.line_break(),
                    cursor.value().to_units()
                ])
            })
            .collect();
        assert_eq!(json!(rows), row[3]);
    }
}
