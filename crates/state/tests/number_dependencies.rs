use codemirror_state::utf16::{self as unit, numeric as js};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
#[test]
fn primitive_equality_controls_computed_dependencies_on_updates_and_reconfiguration() {
    let calls = Arc::new(Mutex::new(vec![]));
    let slot = unit::Compartment::new();
    let f = js::StateField::new(
        |s| s.selection().main().unwrap().head(),
        |_, tr| tr.state.selection().main().unwrap().head(),
    );
    let inputs = unit::Facet::collect();
    let scalar = unit::Facet::new(|v: &[&f64]| v.first().map_or(0., |n| **n));
    let watch = unit::Facet::collect();
    let term = inputs.from_field(f.reader(), {
        let calls = calls.clone();
        move |x| {
            calls.lock().unwrap().push("project");
            x + 1.
        }
    });
    let select = scalar.compute_numeric_many(|d| d.selection(), {
        let calls = calls.clone();
        move |s| {
            calls.lock().unwrap().push("select");
            Ok(vec![s.selection().main().unwrap().head().floor()])
        }
    });
    let dep = watch.compute(
        {
            let scalar = scalar.reader();
            move |d| d.facet(&scalar)
        },
        {
            let calls = calls.clone();
            let scalar = scalar.reader();
            move |s| {
                calls.lock().unwrap().push("watch");
                Ok(*s.facet(&scalar)? as i32)
            }
        },
    );
    let content = unit::Extension::group([term, select]);
    let mut s = js::EditorState::with_extensions(
        js::Text::from_json(r#"["abc"]"#).unwrap(),
        js::EditorSelection::single(0.25, 0.25),
        unit::Extension::group([slot.of(content.clone()), dep, (&f).into()]),
    )
    .unwrap();
    let mut last = None;
    for line in include_str!("fixtures/number_dependencies.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        if step != "start" {
            let mut p = js::TransactionPlan::new(js::ChangeSet::from_json("[3]").unwrap());
            match step {
                "empty" => {}
                "replace equal" => p.effects.push(
                    slot.reconfigure(unit::Extension::group([inputs.of(2.5), scalar.of(1.)])),
                ),
                "restore" => p.effects.push(slot.reconfigure(content.clone())),
                _ => {
                    let h = match step {
                        "same" => 0.25,
                        "same floor" => 0.75,
                        _ => 1.5,
                    };
                    p.selection = Some(js::EditorSelection::single(h, h));
                }
            }
            s = s.apply(&p).unwrap();
        }
        let v = s.facet(&inputs).unwrap();
        let w = s.facet(&watch).unwrap();
        let same = last
            .replace((v.clone(), w.clone()))
            .map(|(a, b)| [Arc::ptr_eq(&a, &v), Arc::ptr_eq(&b, &w)]);
        let mut log = std::mem::take(&mut *calls.lock().unwrap());
        log.sort_unstable();
        assert_eq!(
            json!({"step":step,"inputs":*v,"watch":*w,"field":s.field(&f.reader()),"same":same,"log":log}),
            row
        );
    }
}
