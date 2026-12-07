use super::*;

// Actual visual children, not one height per stored line. In this scene the
// replacement ends at EOF. Its prefix can be a separate TextBlock in the same
// logical line block as the replacement. Both share the line's alignment top.
fn blocks(pair: &Utf16MergeSession, side: Side) -> Vec<Value> {
    let doc = pair.state(side).text();
    let hidden = pair.collapsed_ranges(side).next();
    let mut rows = vec![];
    for i in 1..=doc.line_count() {
        let line = doc.line(i).unwrap().range;
        let mut end = line.end;
        if let Some(r) = &hidden {
            assert_eq!(r.end, doc.len());
            end = end.min(r.start);
        }
        if end > line.start || hidden.is_none() {
            rows.push(json!({"group":line.start,"kind":"text","text":String::from_utf16(&doc.slice_units(line.start..end,&[10]).unwrap()).unwrap()}));
        }
        if let Some(r) = &hidden
            && r.start <= line.end
        {
            rows.push(json!({"group":line.start,"kind":"widget","at":r.start}));
            break;
        }
    }
    rows
}

pub(super) fn replay(mut host: impl FnMut(Value) -> Value) {
    let pair = stock::MergeView::configured(
        state(text("before\nold\ncontext\nbase\nlast")),
        state(text("before\nnew\ncontext\nbase\nlast")),
        stock::Reconfigure {
            collapse: Some(Some(CollapseConfig {
                margin: 1,
                min_size: 1,
            })),
            ..Default::default()
        },
    )
    .unwrap();
    for name in [
        "split-initial",
        "split-collapsed",
        "split-remeasured",
        "split-expanded",
    ] {
        if name == "split-collapsed" {
            let state = pair.b.state();
            let doc = state.text();
            let ch = edit(doc, 1..doc.line(4).unwrap().range.start + 1, "");
            pair.b
                .dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&ch)),
                    ..Default::default()
                }])
                .unwrap();
        }
        if name == "split-expanded" {
            assert!(!pair.expand(Side::B, 0).unwrap());
            assert!(pair.expand(Side::B, 1).unwrap());
        }
        let pair = pair.presentation().unwrap();
        let mut panes = [Side::A, Side::B].map(|side| blocks(&pair, side));
        let sample = host(json!({"op":"splitBlocks","panes":panes}));
        let mut heights = [0.; 2];
        let tops: [Vec<_>; 2] = std::array::from_fn(|i| {
            panes[i]
                .iter()
                .enumerate()
                .map(|(j, r)| {
                    let y = heights[i];
                    heights[i] += if name == "split-collapsed" && r["kind"] == "widget" {
                        CollapseConfig::ESTIMATED_WIDGET_HEIGHT
                    } else {
                        sample[i][j]["height"].as_f64().unwrap()
                    };
                    y
                })
                .collect()
        });
        let spacers = pair
            .plan_alignment(
                heights.map(|content_height| MergePaneGeometry {
                    content_height,
                    document_top: 0.,
                    viewport_start: 0,
                    spacers: &[],
                }),
                |side, pos| {
                    let i = usize::from(side == Side::B);
                    let j = panes[i]
                        .iter()
                        .rposition(|r| r["group"].as_u64().unwrap() as usize <= pos)?;
                    let first = panes[i]
                        .iter()
                        .position(|r| r["group"] == panes[i][j]["group"])?;
                    Some(tops[i][first])
                },
            )
            .unwrap();
        for (pane, plan) in panes.iter_mut().zip(spacers) {
            for s in plan.unwrap_or_default() {
                let slot = if s.after {
                    pane.len()
                } else {
                    pane.iter()
                        .position(|r| r["group"].as_u64() == Some(s.position as u64))
                        .unwrap()
                };
                pane.insert(
                    slot,
                    json!({"group":s.position,"kind":"spacer","height":s.height.max(0.)}),
                );
            }
        }
        let sample = host(json!({"op":"splitBlocks","panes":panes}));
        let extent = |i: usize| {
            let last = sample[i].as_array().unwrap().last().unwrap();
            last["top"].as_f64().unwrap() + last["height"].as_f64().unwrap()
        };
        let widget = panes[1].iter().position(|r| r["kind"] == "widget");
        let block_height: f64 = panes[1]
            .iter()
            .enumerate()
            .take_while(|(_, r)| r["group"] == 0)
            .map(|(i, _)| sample[1][i]["height"].as_f64().unwrap())
            .sum();
        assert_eq!(
            [
                String::from_utf16(&pair.state(Side::B).text().to_units())
                    .unwrap()
                    .replace('\n', "|"),
                widget.map_or("-".into(), |j| panes[1][j]["at"].to_string()),
                block_height.to_string(),
                extent(0).to_string(),
                extent(1).to_string(),
                widget.map_or("-".into(), |j| sample[1][j]["top"]
                    .as_f64()
                    .unwrap()
                    .to_string())
            ],
            fixture(name).as_slice(),
            "{name}"
        );
    }
}

// Install the planned spacers into both measured host stacks. A pane's
// document origin is distinct from its content height and internal line tops.
#[cfg(windows)]
pub(super) fn offset_origins(mut host: impl FnMut(Value) -> Value) {
    for (name, origins) in [("offset-a", [12, 0]), ("offset-b", [0, 12])] {
        let docs = [
            text(&format!("{}\nshared\nend", "A".repeat(24))),
            text("B\nshared\nend"),
        ];
        let pair =
            stock::MergeView::new(state(docs[0].clone()), state(docs[1].clone()), None).unwrap();
        let mut rows = docs.each_ref().map(|d| d.to_lines().iter().enumerate().map(|(i,s)| json!({"kind":"text", "line":i+1,"text":String::from_utf16(s).unwrap()})).collect::<Vec<_>>());
        let mut measure =
            |r: &[Vec<Value>; 2]| host(json!({"op":"splitBlocks","origins":origins,"panes":r}));
        let before = measure(&rows);
        let top = |p: &Value| p["top"].as_f64().unwrap();
        let bottom = |p: &Value| top(p) + p["height"].as_f64().unwrap();
        let geo = [0, 1].map(|i| MergePaneGeometry {
            document_top: top(&before[i][0]),
            content_height: bottom(&before[i][2]) - top(&before[i][0]),
            viewport_start: 0,
            spacers: &[],
        });
        let plan = pair
            .presentation()
            .unwrap()
            .plan_alignment(geo, |side, pos| {
                let i = usize::from(side == Side::B);
                Some(top(&before[i][docs[i].line_at(pos)?.number - 1]) - geo[i].document_top)
            })
            .unwrap();
        for (i, spacers) in plan.into_iter().enumerate() {
            for s in spacers.unwrap_or_default() {
                let index = if s.after {
                    rows[i].len()
                } else {
                    let line = docs[i].line_at(s.position).unwrap().number;
                    rows[i]
                        .iter()
                        .position(|r| r["line"].as_u64() == Some(line as u64))
                        .unwrap()
                };
                rows[i].insert(index, json!({"kind":"spacer","height":s.height.max(0.)}));
            }
        }
        let after = measure(&rows);
        let actual: Vec<_> = (0..2)
            .flat_map(|i| {
                let index = rows[i].iter().position(|r| r["text"] == "shared").unwrap();
                [
                    geo[i].document_top,
                    bottom(after[i].as_array().unwrap().last().unwrap()) - geo[i].document_top,
                    top(&after[i][index]),
                ]
                .map(|v| v.to_string())
            })
            .collect();
        assert_eq!(actual, fixture(name), "{name}");
    }
}

#[test]
fn partial_block_uses_estimate_then_arranged_height() {
    replay(|r| {
        json!(
            r["panes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pane| {
                    let mut y = 0.;
                    pane.as_array()
                        .unwrap()
                        .iter()
                        .map(|b| {
                            let h = match b["kind"].as_str() {
                                Some("widget") => 32.,
                                Some("spacer") => b["height"].as_f64().unwrap(),
                                _ => 20.,
                            };
                            let top = y;
                            y += h;
                            json!({"top":top,"height":h})
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        )
    });
}
