use super::*;
use codemirror_merge::stock as cm;
use std::rc::Rc;

fn mount(
    host: &mut cm::DeletionHost<Vec<cm::DeletionCallback>>,
    vp: Range<usize>,
    make: impl FnMut(&Utf16MountedDeletion, &[cm::DeletionCallback]) -> Vec<cm::DeletionCallback>,
) -> Rc<Vec<cm::DeletionCallback>> {
    host.update(vp, make).unwrap().pop().unwrap().1
}
fn line(v: &cm::Editor, n: usize) -> String {
    String::from_utf16(&v.state().text().to_lines()[n - 1]).unwrap()
}

pub(super) fn replay(mut gui: impl FnMut(Value) -> Value) {
    assert_eq!(gui(json!({"op":"bodySetup"})), true);
    let surface = cm::DeletionSurface::default();
    let owner = cm::Editor::new(unified("A", "B", Default::default()));
    let clone = cm::Editor::new(owner.state());
    let mut a = surface.host(owner.clone());
    let mut b = surface.host(clone.clone());
    let mut calls = 0;
    let first = mount(&mut a, 0..0, |_, buttons| {
        calls += gui(json!({"op":"bodyFactory","id":"shared"}))
            .as_u64()
            .unwrap();
        buttons.to_vec()
    });
    assert_eq!(
        gui(json!({"op":"bodyMount","id":"shared","slot":"a"})),
        json!([true, false])
    );
    let second = mount(&mut b, 0..0, |_, _| panic!("factory called twice"));
    assert!(Rc::ptr_eq(&first, &second));
    let parents = gui(json!({"op":"bodyMount","id":"shared","slot":"b"}));
    assert_eq!(
        [
            calls.to_string(),
            parents[0].to_string(),
            parents[1].to_string()
        ],
        fixture("shared-widget").as_slice()
    );
    assert!(a.update(0..0, |_, _| unreachable!()).unwrap().is_empty());
    assert!(!a.click(&first[1]).unwrap());
    assert_eq!(
        gui(json!({"op":"bodyReject","id":"shared"})),
        "shared:reject"
    );
    assert_eq!(
        [
            b.click(&second[1]).unwrap().to_string(),
            line(&owner, 1),
            line(&clone, 1)
        ],
        fixture("shared-callback").as_slice()
    );

    let mut rows: Vec<_> = (0..260).map(|i| format!("common line {i}")).collect();
    rows[0] = "HEAD-A".into();
    rows[180] = "OLD-180".into();
    rows[259] = "TAIL-A".into();
    let original = rows.join("\n");
    rows[0] = "HEAD-B".into();
    rows[180] = "NEW-180".into();
    rows[259] = "TAIL-B".into();
    let v = cm::Editor::new(unified(&original, &rows.join("\n"), Default::default()));
    let mut host = surface.host(v.clone());
    let far = v.state().text().line(181).unwrap().range;
    let saved = mount(&mut host, far, |_, actions| {
        gui(json!({"op":"bodyFactory","id":"edge"}));
        actions.to_vec()
    });
    gui(json!({"op":"bodyMount","id":"edge","slot":"a"}));
    host.update(0..0, |_, a| a.to_vec()).unwrap();
    let parents = gui(json!({"op":"bodyMount","id":"edge","slot":""}));
    let count = || cm::get_chunks(&v.state()).unwrap().unwrap().chunks.len();
    let before = count();
    assert!(gui(json!({"op":"bodyReject","id":"edge"})).is_null());
    assert!(!host.click(&saved[1]).unwrap());
    assert!(!b.click(&saved[1]).unwrap());
    assert_eq!(
        gui(json!({"op":"bodyReject","id":"edge","saved":true})),
        "edge:reject"
    );
    assert!(saved[1].invoke_saved().unwrap());
    assert_eq!(
        [
            parents[0].to_string(),
            before.to_string(),
            count().to_string(),
            line(&v, 181)
        ],
        fixture("detached-edge").as_slice()
    );
    assert_eq!(
        [line(&v, 1), line(&v, 260)],
        fixture("detached-result").as_slice()
    );
    drop(host);
    assert!(!saved[1].invoke_saved().unwrap());
}
#[test]
fn expanded_body_moves_with_its_controls() {
    let s = unified(
        &("deleted\n".repeat(2005) + "tail"),
        "tail",
        Default::default(),
    );
    let surface = cm::DeletionSurface::default();
    let mut a = surface.host(cm::Editor::new(s.clone()));
    let mut b = surface.host(cm::Editor::new(s));
    let first = a.update(0..0, |_, btn| btn.len()).unwrap().pop().unwrap();
    let second = b
        .update(0..0, |_, _| unreachable!())
        .unwrap()
        .pop()
        .unwrap();
    assert!(Arc::ptr_eq(&first.0.widget, &second.0.widget));
    assert!(Rc::ptr_eq(&first.1, &second.1));
    assert!(a.expand(&first.1).unwrap().is_none());
    let expanded = b.expand(&second.1).unwrap().unwrap();
    assert!(expanded.widget.gap.is_none());
    assert_eq!(expanded.widget.lines.len(), 2005);
    assert!(b.expand(&second.1).unwrap().is_none());
    a.update(1..4, |_, _| unreachable!()).unwrap();
    let remount = a
        .update(0..0, |_, _| unreachable!())
        .unwrap()
        .pop()
        .unwrap();
    assert!(Arc::ptr_eq(&expanded.widget, &remount.0.widget));
    assert!(Rc::ptr_eq(&first.1, &remount.1));
}
#[test]
fn callback_cannot_cross_an_installation_reset() {
    let v = cm::Editor::new(unified("A", "B", Default::default()));
    let mut host = cm::DeletionSurface::default().host(v.clone());
    let saved = mount(&mut host, 0..0, |_, a| a.to_vec());
    let effect = configured_unified_merge_utf16(text("C"), Default::default()).reconfigure();
    v.dispatch(&[TransactionSpec {
        effects: &[effect],
        ..Default::default()
    }])
    .unwrap();
    host.update(0..0, |_, a| a.to_vec()).unwrap();
    assert!(!host.click(&saved[1]).unwrap());
    assert!(!saved[1].invoke_saved().unwrap());
    assert_eq!(line(&v, 1), "B");
}
#[cfg(not(windows))]
#[test]
fn shared_and_detached_callbacks() {
    let mut mounted = std::collections::HashMap::<String, String>::new();
    replay(|r| {
        let id = r["id"].as_str().unwrap_or("");
        match r["op"].as_str().unwrap() {
            "bodySetup" => json!(true),
            "bodyFactory" => json!(2),
            "bodyMount" => {
                let slot = r["slot"].as_str().unwrap();
                mounted.insert(id.to_owned(), slot.to_owned());
                json!([slot == "a", slot == "b"])
            }
            "bodyReject" => {
                if r["saved"] == true || mounted.get(id).is_some_and(|s| !s.is_empty()) {
                    json!(format!("{id}:reject"))
                } else {
                    Value::Null
                }
            }
            _ => unreachable!(),
        }
    });
}
