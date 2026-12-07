use codemirror_state::{
    AnnotationType, EffectMap, MapMode, StateFieldReader,
    TransactionCoordinates::{Original, Sequential},
    utf16::{self as unit, numeric as js},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
fn num(n: f64) -> Value {
    if n.fract() == 0. {
        json!(n as i64)
    } else {
        json!(n)
    }
}
fn probe(
    tr: &js::PreparedTransaction<'_>,
    field: StateFieldReader<f64>,
    effect: &unit::StateEffectType<f64>,
) -> Result<Vec<Value>, js::Error> {
    let s = tr.state()?;
    assert!(std::ptr::eq(s, tr.state()?));
    assert!(s.snapshot().text().same_node(tr.new_doc()?));
    Ok(vec![
        num(*s.field(&field).unwrap()),
        num(s.snapshot().text().length()),
        num(tr.new_selection()?.main().unwrap().head()),
        json!(
            tr.plan()
                .effects
                .iter()
                .filter_map(|e| e.get(effect).copied().map(num))
                .collect::<Vec<_>>()
        ),
    ])
}
fn text(s: &str) -> js::Text {
    unit::Text::from_units(&s.encode_utf16().collect::<Vec<_>>())
        .unwrap()
        .into()
}
#[test]
fn each_hook_and_each_replacement_observes_its_own_cached_graph() {
    for line in include_str!("fixtures/number_transactions.jsonl").lines() {
        let r: Value = serde_json::from_str(line).unwrap();
        let mode = r["mode"].as_str().unwrap();
        let events = Arc::new(Mutex::new(vec![]));
        let slot = unit::Compartment::new();
        let note = AnnotationType::new();
        let pos = unit::StateEffectType::with_numeric_mapping(|p: &f64, c| {
            EffectMap::Replace(c.desc().map_pos(*p, 1., MapMode::Simple).unwrap().unwrap())
        });
        let field = js::StateField::new(|s| s.selection().main().unwrap().head(), {
            let events = events.clone();
            move |old, tr| {
                let h = tr.new_selection.main().unwrap().head();
                events
                    .lock()
                    .unwrap()
                    .push(json!(["field", num(*old), num(h)]));
                old + h
            }
        });
        let read = field.reader();
        let observe = {
            let events = events.clone();
            let pos = pos.clone();
            move |name: &str, tr: &js::PreparedTransaction<'_>| {
                let mut event = vec![json!(name)];
                event.extend(probe(tr, read, &pos)?);
                events.lock().unwrap().push(json!(event));
                Ok::<_, js::Error>(())
            }
        };
        let change = unit::ChangeFilter::new_numeric({
            let observe = observe.clone();
            let mode = mode.to_owned();
            move |tr| {
                observe("change", tr)?;
                Ok(match mode.as_str() {
                    "protect" => unit::ChangePermission::Protect(vec![0.75..1.5]),
                    "reject" => unit::ChangePermission::Reject,
                    _ => unit::ChangePermission::Allow,
                })
            }
        });
        let filter = unit::TransactionFilter::new_numeric({
            let observe = observe.clone();
            let pos = pos.clone();
            let replace = mode == "replacement";
            move |tr| {
                observe("filter", tr)?;
                Ok(if replace {
                    let mut p = js::TransactionPlan::new(js::ChangeSet::replace(
                        4.,
                        0.25,
                        0.25,
                        text("Q"),
                    )?);
                    p.selection = Some(js::EditorSelection::single(0.75, 0.75));
                    p.effects.push(pos.of(1.75));
                    unit::CandidateFilterResult::Specs(vec![(Original, p)])
                } else {
                    unit::CandidateFilterResult::Keep
                })
            }
        });
        let ext = unit::TransactionExtender::new_numeric({
            let pos = pos.clone();
            let note = note.clone();
            let keep = mode == "keep";
            move |tr| {
                observe("extend", tr)?;
                Ok((!keep).then(|| unit::TransactionExtension {
                    annotations: vec![note.of(7)],
                    effects: vec![pos.of(0.625)],
                    ..Default::default()
                }))
            }
        });
        let head = if mode == "checked start" { 1. } else { 0.25 };
        let start = js::EditorState::with_extensions(
            text("abcd"),
            js::EditorSelection::single(head, head),
            unit::Extension::group([
                slot.of(&field),
                unit::TRANSACTION_FILTER.of(filter),
                unit::TRANSACTION_EXTENDER.of(ext),
                unit::CHANGE_FILTER.of(change),
            ]),
        )
        .unwrap();
        let mut a =
            js::TransactionPlan::new(js::ChangeSet::replace(4., 0.5, 1.75, text("Z")).unwrap());
        a.effects.push(pos.of(2.25));
        let seq = mode == "keep";
        let mut b = js::TransactionPlan::new(
            js::ChangeSet::replace(if seq { 3.75 } else { 4. }, 2., 2., text("!")).unwrap(),
        );
        b.effects.push(pos.of(3.125));
        b.selection = Some(js::EditorSelection::single(1.25, 1.25));
        let tr = start
            .prepare_transaction(
                [(Original, a), (if seq { Sequential } else { Original }, b)],
                mode != "bypass",
            )
            .unwrap();
        assert_eq!(json!(probe(&tr, read, &pos).unwrap()), r["result"]);
        assert_eq!(json!(tr.plan().annotation(&note)), r["annotation"]);
        let actual = tr.plan().changes.to_json().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&actual).unwrap(),
            r["changes"]
        );
        let end = tr.apply().unwrap();
        assert_eq!(
            String::from_utf16(&end.snapshot().slice_doc(0., None)).unwrap(),
            r["doc"]
        );
        assert_eq!(num(*start.field(&read).unwrap()), r["retained"]);
        assert_eq!(json!(*events.lock().unwrap()), r["events"]);
    }
}
