use super::*;

fn check(name: &str, values: &[String]) {
    assert_eq!(values, fixture(name), "{name}");
}

#[derive(Clone)]
struct Button {
    id: String,
    action: Utf16DeletionAction,
}

pub(super) fn replay(mut host: impl FnMut(Value) -> Value) {
    let mut lines: Vec<_> = (0..260).map(|i| format!("common line {i}")).collect();
    lines[180] = "OLD-180".into();
    let orig = lines.join("\n");
    lines[180] = "NEW-180".into();
    let mut s = unified(&orig, &lines.join("\n"), Default::default());
    let mut widgets = Utf16DeletionHosts::default();
    let mut count = 0;
    let mut captured = vec![];
    fn show(
        s: &EditorState,
        first: usize,
        widgets: &mut Utf16DeletionHosts<Vec<Button>>,
        count: &mut usize,
        host: &mut impl FnMut(Value) -> Value,
    ) -> Vec<(usize, Button)> {
        let vp =
            s.text().line(first).unwrap().range.start..s.text().line(first + 4).unwrap().range.end;
        let bodies = widgets
            .update(s, vp, |_, actions| {
                actions
                    .iter()
                    .map(|action| {
                        *count += 1;
                        let kind = match action.kind {
                            MergeControlKind::Accept => "accept",
                            MergeControlKind::Reject => "reject",
                        };
                        let id = format!("u{count}");
                        let actual = host(json!({"op":"factory","kind":kind,"id":id}));
                        assert_eq!(actual, id);
                        Button {
                            id,
                            action: action.clone(),
                        }
                    })
                    .collect()
            })
            .unwrap();
        let mut buttons = vec![];
        for (item, node) in bodies {
            buttons.extend(node.iter().map(|b| (item.at, b.clone())));
        }
        let ids = buttons
            .iter()
            .map(|(_, b)| b.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(host(json!({"op":"attach","ids":ids})), ids.join(","));
        buttons
    }
    for name in [
        "custom-cold",
        "custom-mount",
        "custom-away",
        "custom-remap",
        "custom-reject",
        "custom-accept",
        "custom-destroy",
    ] {
        if name == "custom-remap" {
            let ch = edit(s.text(), 0..0, "prefix\n");
            s = s
                .prepare_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&ch)),
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
            show(&s, 1, &mut widgets, &mut count, &mut host);
        }
        if name == "custom-destroy" {
            drop(std::mem::take(&mut widgets));
            host(json!({"op":"attach","ids":[]}));
            check(
                name,
                &[host(json!({"op":"connected","id":"u1"})).to_string()],
            );
            continue;
        }
        let far = matches!(name, "custom-mount" | "custom-remap" | "custom-reject");
        let buttons = show(
            &s,
            if far { 181 } else { 1 },
            &mut widgets,
            &mut count,
            &mut host,
        );
        match name {
            "custom-cold" => check(name, &[count.to_string()]),
            "custom-mount" => {
                captured = buttons.iter().map(|(_, b)| b.clone()).collect();
                check(
                    name,
                    &[
                        captured
                            .iter()
                            .map(|b| format!("{:?}", b.action.kind).to_lowercase())
                            .collect::<Vec<_>>()
                            .join(","),
                        host(json!({"op":"connected","id":captured[0].id})).to_string(),
                        host(json!({"op":"connected","id":captured[1].id})).to_string(),
                    ],
                );
            }
            "custom-away" => {
                assert!(host(json!({"op":"activate","id":captured[1].id})).is_null());
                assert!(widgets.activate(&s, &captured[1].action).unwrap().is_none());
                // A direct invocation of the JS callback still prevents default.
                // The native host has no DOM event; compare attachment and chunks.
                assert_eq!(
                    host(json!({"op":"connected","id":captured[0].id})).to_string(),
                    fixture(name)[0]
                );
                assert_eq!(
                    unified_merge_state_utf16(&s)
                        .unwrap()
                        .unwrap()
                        .chunks()
                        .len()
                        .to_string(),
                    fixture(name)[3]
                );
            }
            "custom-remap" => {
                assert_eq!(buttons[0].1.id, captured[0].id);
                check(
                    name,
                    &[
                        count.to_string(),
                        buttons[0].0.to_string(),
                        host(json!({"op":"connected","id":captured[1].id})).to_string(),
                    ],
                );
            }
            _ => {
                let button = if name == "custom-reject" {
                    &captured[1]
                } else {
                    &buttons[0].1
                };
                let clicked = host(json!({"op":"activate","id":button.id}));
                assert_eq!(clicked, button.id);
                let plan = widgets.activate(&s, &button.action).unwrap().unwrap();
                s = s
                    .prepare_transaction(&[plan.as_spec()])
                    .unwrap()
                    .apply()
                    .unwrap()
                    .state;
                assert!(widgets.activate(&s, &button.action).unwrap().is_none());
                let merge = unified_merge_state_utf16(&s).unwrap().unwrap();
                let (doc, line) = if name == "custom-reject" {
                    (s.text(), 182)
                } else {
                    (merge.original(), 1)
                };
                check(
                    name,
                    &[
                        (clicked == button.id).to_string(),
                        String::from_utf16(
                            &doc.slice_units(doc.line(line).unwrap().range, &[10])
                                .unwrap(),
                        )
                        .unwrap(),
                        merge.chunks().len().to_string(),
                    ],
                );
            }
        }
    }

    let r = stock::MergeView::new(state(text("A")), state(text("B")), None).unwrap();
    r.reconfigure(stock::Reconfigure {
        revert_to: Some(Some(Side::B)),
        ..Default::default()
    })
    .unwrap();
    let mut nodes = Utf16RevertNodes::default();
    let mut calls = 0;
    let mut first = None;
    for name in [
        "initial",
        "revert-retain",
        "revert-flip",
        "revert-render-reset",
    ] {
        match name {
            "revert-retain" => {
                r.reconfigure(stock::Reconfigure {
                    first: Some(Side::A),
                    highlight: Some(false),
                    ..Default::default()
                })
                .unwrap();
            }
            "revert-flip" => {
                r.reconfigure(stock::Reconfigure {
                    first: Some(Side::B),
                    gutter: Some(false),
                    ..Default::default()
                })
                .unwrap();
            }
            "revert-render-reset" => r
                .reconfigure(stock::Reconfigure {
                    new_renderer: true,
                    ..Default::default()
                })
                .unwrap(),
            _ => (),
        }
        let controls = r
            .update_revert_controls([0..1, 0..1], |_| Some(0.))
            .unwrap();
        let ids = nodes
            .update(&controls, |_| {
                calls += 1;
                let id = format!("r{calls}");
                host(json!({"op":"factory","kind":"revert","id":id}));
                id
            })
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(host(json!({"op":"attach","ids":ids})), ids.join(","));
        if name == "initial" {
            first = Some(controls[0].id.clone());
            continue;
        }
        let paint = r.presentation().unwrap().pane_paint(Side::A, 0..1).unwrap();
        assert!(paint.text.is_empty());
        match name {
            "revert-retain" => {
                assert!(!paint.gutter.is_empty());
                check(
                    name,
                    &[
                        calls.to_string(),
                        (ids[0] == "r1").to_string(),
                        (!paint.text.is_empty()).to_string(),
                        (!paint.gutter.is_empty()).to_string(),
                    ],
                );
            }
            "revert-flip" => check(
                name,
                &[
                    calls.to_string(),
                    host(json!({"op":"connected","id":"r1"})).to_string(),
                    (!paint.gutter.is_empty()).to_string(),
                ],
            ),
            _ => {
                check(name, &[calls.to_string()]);
                let stale = r.click_revert_control(first.as_ref().unwrap()).unwrap();
                assert_eq!(host(json!({"op":"activate","id":ids[0]})), ids[0]);
                let ok = r.click_revert_control(&controls[0].id).unwrap();
                check(
                    "revert-activate",
                    &[
                        stale.to_string(),
                        ok.to_string(),
                        String::from_utf16(&r.b.state().text().to_units()).unwrap(),
                    ],
                );
            }
        }
    }
    filtered_control(&mut host);
    paired_filters::constructor_host(&mut host);
}

fn filtered_control(host: &mut impl FnMut(Value) -> Value) {
    let scenario = paired_control::FilteredPair::new();
    let p = &scenario.pair;
    let doc = |v: &stock::Editor| String::from_utf16(&v.state().text().to_units()).unwrap();
    fn mount(host: &mut impl FnMut(Value) -> Value, id: &str) {
        assert_eq!(host(json!({"op":"factory","kind":"revert","id":id})), id);
        assert_eq!(host(json!({"op":"attach","ids":[id]})), id);
    }
    for (target, name) in [
        (Side::B, "ordered-control-b"),
        (Side::A, "ordered-control-a"),
    ] {
        let scenario = paired_control::FilteredPair::ordered(target);
        let p = &scenario.pair;
        let id = scenario.control().unwrap();
        mount(host, name);
        assert_eq!(host(json!({"op":"activate","id":name})), name);
        let handled = p.click_revert_control(&id).unwrap();
        assert!(scenario.control().is_none());
        host(json!({"op":"attach","ids":[]}));
        check(
            name,
            &[
                handled.to_string(),
                doc(&p.a),
                doc(&p.b),
                p.chunks().len().to_string(),
                host(json!({"op":"connected","id":name})).to_string(),
            ],
        );
    }
    let first = scenario.control().unwrap();
    mount(host, "filtered-1");
    assert_eq!(
        host(json!({"op":"activate","id":"filtered-1"})),
        "filtered-1"
    );
    let handled = p.click_revert_control(&first).unwrap();
    assert!(scenario.control().is_none());
    host(json!({"op":"attach","ids":[]}));
    check(
        "paired-control-filter",
        &[
            handled.to_string(),
            doc(&p.a),
            doc(&p.b),
            p.chunks().len().to_string(),
            host(json!({"op":"connected","id":"filtered-1"})).to_string(),
        ],
    );
    scenario.continue_edit();
    let current = scenario.control().unwrap();
    mount(host, "filtered-2");
    assert!(host(json!({"op":"activate","id":"filtered-1"})).is_null());
    let stale = p.click_revert_control(&first).unwrap();
    assert_eq!(
        host(json!({"op":"activate","id":"filtered-2"})),
        "filtered-2"
    );
    let ok = p.click_revert_control(&current).unwrap();
    check(
        "paired-control-continue",
        &[
            stale.to_string(),
            ok.to_string(),
            doc(&p.b),
            p.chunks().len().to_string(),
        ],
    );
}

#[test]
fn shared_start_state_does_not_transfer_native_controls_between_views() {
    let s = unified("A", "B", Default::default());
    let mut a = Utf16DeletionHosts::default();
    let mut b = Utf16DeletionHosts::default();
    let (_, left) = a
        .update(&s, 0..0, |_, buttons| buttons.to_vec())
        .unwrap()
        .pop()
        .unwrap();
    let (_, right) = b
        .update(&s, 0..0, |_, buttons| buttons.to_vec())
        .unwrap()
        .pop()
        .unwrap();
    assert!(!std::rc::Rc::ptr_eq(&left, &right));
    assert!(a.activate(&s, &right[0]).unwrap().is_none());
    assert!(a.activate(&s, &left[0]).unwrap().is_some());
    // Chrome resolves a disconnected node to a document edge. Native only
    // dispatches for mounted nodes, even with an actionable chunk at that edge.
    a.update(&s, 1..1, |_, _| unreachable!()).unwrap();
    assert!(a.activate(&s, &left[0]).unwrap().is_none());
}

#[test]
fn expanded_and_disabled_factories_do_not_leave_live_controls() {
    let s = unified(
        &("deleted\n".repeat(2005) + "tail"),
        "tail",
        Default::default(),
    );
    let mut hosts = Utf16DeletionHosts::default();
    let (_, node) = hosts
        .update(&s, 0..0, |_, actions| actions.to_vec())
        .unwrap()
        .pop()
        .unwrap();
    hosts.update(&s, 1..4, |_, _| unreachable!()).unwrap();
    assert!(hosts.expand(&node).unwrap().is_none());
    let (_, again) = hosts
        .update(&s, 0..0, |_, _| unreachable!())
        .unwrap()
        .pop()
        .unwrap();
    let expanded = hosts.expand(&again).unwrap().unwrap();
    check(
        "custom-gap",
        &[
            again.len().to_string(),
            std::rc::Rc::ptr_eq(&node, &again).to_string(),
            expanded.widget.lines.len().to_string(),
            expanded.widget.gap.is_some().to_string(),
        ],
    );
    assert!(hosts.expand(&again).unwrap().is_none());
    let old = node[0].clone();
    let weak = std::rc::Rc::downgrade(&node);
    drop(again);
    drop(node);
    let disabled = unified(
        "before",
        "after",
        Utf16UnifiedMergeConfig {
            merge_controls: Some(false),
            ..Default::default()
        },
    );
    let (_, quiet) = hosts
        .update(&disabled, 0..0, |_, actions| actions.to_vec())
        .unwrap()
        .pop()
        .unwrap();
    assert!(weak.upgrade().is_none());
    assert!(quiet.is_empty());
    assert!(hosts.activate(&disabled, &old).unwrap().is_none());
    assert!(accept_chunk_utf16(&disabled, None).unwrap().is_some());
}

#[test]
fn factories_retain_nodes_and_resolve_only_mounted_actions() {
    let mut attached = vec![];
    replay(|r| match r["op"].as_str().unwrap() {
        "framePanes" => json!([0, 1].map(|i: usize| {
            [
                100.,
                0.,
                r["lineHeights"][i].as_f64().unwrap()
                    + r["spacers"][i]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|s| s.as_f64().unwrap())
                        .sum::<f64>(),
            ]
        })),
        "factory" => r["id"].clone(),
        "attach" => {
            attached = serde_json::from_value::<Vec<String>>(r["ids"].clone()).unwrap();
            json!(attached.join(","))
        }
        "connected" => json!(attached.iter().any(|s| r["id"] == *s)),
        "activate" => {
            if attached.iter().any(|s| r["id"] == *s) {
                r["id"].clone()
            } else {
                Value::Null
            }
        }
        _ => unreachable!(),
    });
}
