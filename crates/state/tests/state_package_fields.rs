use codemirror_state::utf16::{self as unit, numeric as js};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn num(n: f64) -> Value {
    if n.fract() == 0. {
        json!(n as i64)
    } else {
        json!(n)
    }
}
fn read(state: &js::StateSnapshot) -> Value {
    let sel = state.selection();
    let h = sel.main().unwrap().head();
    let line = state.text().line_at(h).unwrap();
    let mut slice = String::new();
    unit::write_json_string(&mut slice, state.slice_doc(0., Some(h))).unwrap();
    json!([
        num(h),
        sel.ranges().len(),
        num(state.text().length()),
        line.number,
        num(line.from),
        num(line.to),
        slice
    ])
}

#[test]
fn fields_read_fractional_geometry_without_creating_a_checked_position() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/state_package.json")).unwrap();
    for (multiple, row) in [false, true]
        .into_iter()
        .zip(fixture["fields"].as_array().unwrap())
    {
        let events = Arc::new(Mutex::new(Vec::new()));
        let field = js::StateField::new(
            {
                let events = events.clone();
                move |s| {
                    events.lock().unwrap().push("create");
                    json!([read(s)])
                }
            },
            {
                let events = events.clone();
                move |old, tr| {
                    events.lock().unwrap().push("update");
                    json!([
                        old.as_array().unwrap().len(),
                        read(tr.start),
                        read(tr.state),
                        tr.new_selection.ranges().len(),
                        num(tr.new_selection.main().unwrap().head()),
                        !tr.changes.desc().is_empty()
                    ])
                }
            },
        );
        let s = js::StateSnapshot::from_json(
            r#"{"doc":"a😀|B\ud800","selection":{"ranges":[{"anchor":1.5,"head":1.5}],"main":0}}"#,
            &[124],
            multiple,
        )
        .unwrap();
        assert!(s.to_checked().is_err());
        let initial = js::EditorState::new(s, [(&field).into(), (&field).into()]);
        let reader = field.reader();
        let mut state = initial.clone();
        assert_eq!(state.field(&reader).unwrap(), &row["rows"][0]);
        let multi = js::EditorSelection::create(
            vec![
                js::SelectionRange::new(0.25, 0.25),
                js::SelectionRange::new(4.75, 4.75),
            ],
            1.,
        )
        .unwrap();
        for (n, selection) in [None, Some(&multi), None].into_iter().enumerate() {
            let obs = &row["rows"][n + 1];
            let changes = js::ChangeSet::from_json(obs[0].as_str().unwrap()).unwrap();
            state = state.update(&changes, selection).unwrap();
            let value = state.field(&reader).unwrap();
            assert_eq!(value, &obs[1]);
            assert_eq!(
                json!(std::ptr::eq(value, state.field(&reader).unwrap())),
                obs[2]
            );
            // The head can become integral while the document still has a fractional length.
            assert!(state.snapshot().to_checked().is_err());
        }
        let changes = js::ChangeSet::from_json("[6.5]").unwrap();
        assert_eq!(
            state
                .update(&changes, Some(&js::EditorSelection::single(99., 99.)))
                .err(),
            Some(js::Error::RangeError)
        );
        assert_eq!(row["invalid"], "RangeError");
        assert_eq!(initial.field(&reader).unwrap(), &row["retained"]);
        assert_eq!(json!(*events.lock().unwrap()), row["events"]);
    }
}

#[test]
fn same_field_definition_and_reader_work_on_checked_transactions() {
    let field = js::StateField::new(read, |_, tr| read(tr.state));
    let source = r#"{"doc":"a😀|B\ud800","selection":{"ranges":[{"anchor":2,"head":2}],"main":0}}"#;
    let unit = unit::EditorState::from_json_with_config(
        source,
        unit::StateConfig::new(&[124], false).with_field(field.checked_field()),
    )
    .unwrap();
    let start = js::EditorState::new((&unit).into(), [(&field).into()]);
    let compare = |u: &unit::EditorState, s: &js::EditorState| {
        assert_eq!(
            u.field(&field.reader()).unwrap().as_deref(),
            s.field(&field.reader())
        )
    };
    compare(&unit, &start);
    let change = js::ChangeSet::from_json(r#"[1,[0,"!"],5]"#).unwrap();
    let checked = change.to_checked().unwrap();
    let tr = unit
        .prepare_transaction(&[unit::TransactionSpec {
            changes: Some(unit::TransactionChanges::Prepared(&checked)),
            ..Default::default()
        }])
        .unwrap();
    compare(tr.state().unwrap(), &start.update(&change, None).unwrap());
    compare(&unit, &start);
}
