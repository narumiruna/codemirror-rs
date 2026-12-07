use codemirror_state::{
    MapMode, TransactionCoordinates,
    utf16::{self as unit, numeric as js},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
fn read(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}
fn number(n: f64) -> Value {
    if n == 0. && n.is_sign_negative() {
        json!("-0")
    } else if n.fract() == 0. {
        json!(n as i64)
    } else {
        json!(n)
    }
}
#[test]
fn number_range_plans_retain_mapping_order_and_original_coordinates() {
    for line in include_str!("fixtures/number_range_edit.jsonl").lines() {
        let row = read(line);
        let events = Arc::new(Mutex::new(vec![]));
        let e = events.clone();
        let effect = unit::StateEffectType::with_numeric_mapping(move |p: &f64, c| {
            let js::EffectMapping::Full(c) = c else {
                panic!()
            };
            e.lock()
                .unwrap()
                .push(json!(["map", number(*p), read(&c.to_json().unwrap())]));
            unit::EffectMap::Replace(c.desc().map_pos(*p, -1., MapMode::Simple).unwrap().unwrap())
        });
        let first = match row["op"].as_str() {
            Some("negative zero") => -0.,
            Some("negative start") => -0.5,
            _ => 0.25,
        };
        let e = events.clone();
        let change = unit::ChangeFilter::new_numeric(move |tr| {
            e.lock().unwrap().push(json!([
                "hook",
                read(&tr.plan().changes.to_json()?),
                number(tr.new_selection()?.main().unwrap().head())
            ]));
            Ok(unit::ChangePermission::Allow)
        });
        let state = js::EditorState::with_extensions(
            js::Text::from_json(r#"["abcd","xyz"]"#).unwrap(),
            js::EditorSelection::create(
                vec![
                    js::SelectionRange::new(first, first),
                    js::SelectionRange::new(3.5, 2.5),
                    js::SelectionRange::new(6.75, 6.75),
                ],
                1.,
            )
            .unwrap(),
            unit::Extension::group([
                unit::StateConfig::new(&[124], true).into(),
                unit::CHANGE_FILTER.of(change),
            ]),
        )
        .unwrap();
        let plan = if row["op"] == "replace" {
            state.replace_selection(&state.to_text(&[65, 124, 90]).unwrap())
        } else {
            state.change_by_range(|r| {
                let r = r.unwrap();
                events
                    .lock()
                    .unwrap()
                    .push(json!(["visit", number(r.anchor()), number(r.head())]));
                if row["op"] == "callback error" && r.from > 2. {
                    return Err(js::Error::RangeError);
                }
                Ok(js::RangeEdit {
                    changes: js::ChangeSet::replace(8., r.from, r.to, state.to_text(&[33])?)?,
                    selection: js::SelectionRange::cursor(r.from + 0.5, 1., None, None),
                    effects: vec![effect.of(r.from + 0.25)],
                })
            })
        };
        let actual = match plan {
            Ok(plan) => {
                let next = state
                    .prepare_transaction([(TransactionCoordinates::Original, plan.clone())], true)
                    .unwrap()
                    .apply()
                    .unwrap();
                let snap = next.snapshot();
                json!({"changes":read(&plan.changes.to_json().unwrap()),"doc":read(&snap.text().to_json()),"selection":read(&snap.selection().to_json().unwrap()),"length":number(snap.text().length()),"effects":plan.effects.iter().map(|e|number(*e.get(&effect).unwrap())).collect::<Vec<_>>()})
            }
            Err(js::Error::RangeError) => json!("RangeError"),
            Err(e) => panic!("{e:?}"),
        };
        assert_eq!(actual, row["result"], "{line}");
        assert_eq!(json!(*events.lock().unwrap()), row["events"], "{line}");
    }
}
