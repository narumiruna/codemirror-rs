use codemirror_state::{
    ConfigurationError,
    TransactionCoordinates::Original,
    utf16::{self as unit, numeric as js},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn signed_zero(expected: &Value) {
    let field = js::StateField::new(
        |s| s.selection().main().unwrap().head().is_sign_negative(),
        |_, t| {
            t.state
                .selection()
                .main()
                .unwrap()
                .head()
                .is_sign_negative()
        },
    );
    let start = js::EditorState::with_extensions(
        js::Text::from_json(r#"["a"]"#).unwrap(),
        js::EditorSelection::single(0., 0.),
        (&field).into(),
    )
    .unwrap();
    let identity = js::ChangeSet::from_json("[1]").unwrap();
    let p = start
        .update(&identity, Some(&js::EditorSelection::single(-0., -0.)))
        .unwrap();
    let n = p.update(&identity, None).unwrap();
    let rows = [&start, &p, &n, &start].map(|s| {
        let h = s.snapshot().selection().main().unwrap().head();
        assert_eq!(s.to_checked().is_err(), h.is_sign_negative());
        json!([s.field(&field.reader()), h.is_sign_negative(), h as i32])
    });
    assert_eq!(json!(rows), *expected);
}
#[test]
fn ordinary_callbacks_require_only_the_geometry_they_read() {
    for line in include_str!("fixtures/number_projections.jsonl").lines() {
        let r: Value = serde_json::from_str(line).unwrap();
        if let Some(expected) = r.get("sign") {
            signed_zero(expected);
            continue;
        }
        let initial = r["initial"].as_f64().unwrap();
        let primary = r["useMain"].as_bool().unwrap();
        let events = Arc::new(Mutex::new(vec![]));
        let slot = unit::Compartment::new();
        let count =
            unit::Facet::new(|xs: &[&Value]| xs.first().map_or(Value::Null, |v| (*v).clone()));
        let field = unit::StateField::new(|_| Ok(-1i64), {
            let events = events.clone();
            move |_, tr| {
                events.lock().unwrap().push(json!("update"));
                let sel = tr.state().selection();
                Ok(if primary {
                    sel.main().head()
                } else {
                    sel.ranges().len()
                } as i64)
            }
        });
        let f = field.reader();
        let current = count.compute(
            |d| {
                d.field(&f);
                d.selection();
            },
            {
                let events = events.clone();
                move |s| {
                    events.lock().unwrap().push(json!("compute"));
                    let sel = s.selection();
                    Ok(json!([
                        *s.field(&f)?.unwrap(),
                        sel.ranges().len(),
                        sel.main_index()
                    ]))
                }
            },
        );
        let filter = unit::TransactionFilter::new_numeric({
            let count = count.reader();
            let events = events.clone();
            move |tr| {
                events.lock().unwrap().push(json!("filter"));
                let s = tr.state()?;
                let mut e = events.lock().unwrap();
                e.push((*s.facet(&count)?).clone());
                e.push(json!(std::ptr::eq(s, tr.state()?)));
                let mut p = js::TransactionPlan::new(js::ChangeSet::from_json("[4]")?);
                p.selection = Some(js::EditorSelection::single(1., 1.));
                Ok(unit::CandidateFilterResult::Specs(vec![(Original, p)]))
            }
        });
        let root = unit::Extension::group([
            unit::StateConfig::new(&[], true).into(),
            slot.of(unit::Extension::group([(&field).into(), current.clone()])),
            unit::TRANSACTION_FILTER.of(filter),
        ]);
        let start = js::EditorState::with_extensions(
            js::Text::from_json(r#"["abcd"]"#).unwrap(),
            js::EditorSelection::single(initial, initial),
            root,
        )
        .unwrap();
        events.lock().unwrap().clear();
        let mut p = js::TransactionPlan::new(
            js::ChangeSet::from_json(if initial == 0. {
                "[4]"
            } else {
                r#"[0.25,[0.5,"z"],3.25]"#
            })
            .unwrap(),
        );
        p.effects
            .push(slot.reconfigure(unit::Extension::group([current, (&field).into()])));
        p.selection = Some(
            js::EditorSelection::create(
                vec![
                    js::SelectionRange::new(0.5, 0.5),
                    js::SelectionRange::new(2., 2.),
                ],
                2.,
            )
            .unwrap(),
        );
        let outcome = match start
            .prepare_transaction([(Original, p)], true)
            .and_then(|t| t.apply())
        {
            Ok(s) => json!([
                s.facet(&count).unwrap().as_ref(),
                s.snapshot().selection().main().unwrap().head() as i64
            ]),
            Err(js::Error::Configuration(ConfigurationError::InvalidFieldData)) => {
                json!("TypeError")
            }
            Err(e) => panic!("{e:?}"),
        };
        assert_eq!(outcome, r["result"]);
        assert_eq!(json!(*events.lock().unwrap()), r["events"]);
        let h = start.snapshot().selection().main().unwrap().head();
        assert_eq!(
            json!([
                start.facet(&count).unwrap().as_ref(),
                if h == 0. { json!(0) } else { json!(h) }
            ]),
            r["retained"]
        );
    }
}
