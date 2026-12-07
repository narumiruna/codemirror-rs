use super::*;

#[test]
fn whole_unmeasured_gap_not_a_sequence_of_individual_wraps() {
    let doc = text(&vec!["12345678"; 450].join("\n"));
    let pair = Utf16MergeSession::new(state(doc.clone()), state(doc.clone()), Default::default());
    let heights = [("estimate-a", 10.5), ("estimate-b", 20.5)].map(|(name, width)| {
        // Public Chromium render viewport is the measurement input. Compare
        // public block queries outside it; do not measure those lines first.
        let n = fixture(name)[0].parse::<usize>().unwrap();
        let mut known = vec![None; 450];
        known[..n].fill(Some(20.));
        estimated_wrap_heights(&doc, &known, 20., width).unwrap()
    });
    let layout = pair
        .wrapped_layout(heights.each_ref().map(Vec::as_slice), 0., 100.)
        .unwrap();
    for (i, name) in ["estimate-a", "estimate-b"].into_iter().enumerate() {
        assert_eq!(
            [
                format!("{:.0}", 1000. * heights[i][199]),
                format!("{:.0}", 1000. * layout.panes[i].line_tops[199]),
                format!("{:.0}", layout.content_height)
            ],
            fixture(name)[1..]
        );
    }
    assert!(estimated_wrap_heights(&doc, &[None], 20., 10.).is_none());
    assert!(estimated_wrap_heights(&doc, &vec![Some(f64::NAN); 450], 20., 10.).is_none());
}

pub(super) fn replay(mut host: impl FnMut(Value) -> Value) {
    let rows: Vec<_> = (0..450).map(|i| format!("{i:03}")).collect();
    let mut a = rows.clone();
    a[150] = "X".repeat(55);
    let mut pair = Utf16MergeSession::new(
        state(text(&a.join("\n"))),
        state(text(&rows.join("\n"))),
        Default::default(),
    );
    let mut lines = [a, rows];
    let mut known = [Side::A, Side::B].map(|side| Utf16WrapMeasurements::new(pair.state(side)));
    let mut offset = 0.;
    let mut last: Option<WrappedMergeLayout> = None;
    for (name, scroll, added, focused) in [
        ("virtual-cold", Some(0.), 0, false),
        ("virtual-measured", Some(3040.), 0, false),
        ("virtual-focused", None, 2, true),
        ("virtual-blurred", None, 1, false),
        ("virtual-retained", Some(0.), 0, false),
    ] {
        if let Some(y) = scroll {
            offset = y;
        }
        let doc = pair.state(Side::A).text();
        let mut anchor = None;
        if added != 0 {
            let event = host(
                json!({"op":"editVirtual","focus":focused,"text":"new\n".repeat(added),"scroll":offset}),
            );
            offset = event["scroll"].as_f64().unwrap();
            if event["focus"] == true {
                anchor = last.as_ref().unwrap().anchor(Side::A, doc, 100.);
            }
            let prefix = event["text"].as_str().unwrap();
            let changes = edit(doc, 0..0, prefix);
            let step = pair
                .dispatch(
                    Side::A,
                    &[TransactionSpec {
                        changes: Some(TransactionChanges::Prepared(&changes)),
                        ..Default::default()
                    }],
                )
                .unwrap();
            if let Some(anchor) = &mut anchor {
                anchor.map(Side::A, step.changes().desc()).unwrap();
            }
            lines[0].splice(0..0, prefix.lines().map(str::to_owned));
            known[0].map(&step).unwrap();
            assert!(known[0].record(step.start(), 150, 999.).is_err());
        }
        let mut settled = false;
        for _ in 0..5 {
            let hs = [Side::A, Side::B].map(|side| {
                let i = usize::from(side == Side::B);
                estimated_wrap_heights(
                    pair.state(side).text(),
                    known[i].rows(),
                    20.,
                    [10.5, 20.5][i],
                )
                .unwrap()
            });
            let layout = pair
                .wrapped_layout(hs.each_ref().map(Vec::as_slice), offset, 100.)
                .unwrap();
            if let Some(anchor) = anchor.take() {
                offset = anchor
                    .resolve(&layout, pair.state(Side::A).text(), offset, 100.)
                    .unwrap();
                continue;
            }
            let panes = [0, 1].map(|i| {
                lines[i]
                    .iter()
                    .enumerate()
                    .filter_map(|(j, s)| {
                        let y = layout.panes[i].line_tops[j];
                        (y + hs[i][j] > offset - 100. && y < offset + 200.)
                            .then(|| json!({"i":j,"text":s,"y":y,"next":s=="151"}))
                    })
                    .collect::<Vec<_>>()
            });
            let result = host(
                json!({"op":"virtualFrame","panes":panes,"scroll":offset,"height":layout.content_height,"widths":[10.5,20.5]}),
            );
            let mut measured = result["heights"].as_array().unwrap().iter();
            let mut changed = false;
            for i in 0..2 {
                for row in &panes[i] {
                    let j = row["i"].as_u64().unwrap() as usize;
                    let h = measured.next().unwrap().as_f64().unwrap();
                    changed |= known[i]
                        .record(pair.state([Side::A, Side::B][i]), j, h)
                        .unwrap();
                }
            }
            assert!(measured.next().is_none());
            if changed {
                continue;
            }
            let mut values = vec![result["scroll"].as_f64().unwrap().to_string()];
            for (i, pane) in lines.iter().enumerate() {
                let next = pane.iter().position(|s| s == "151").unwrap();
                let y = result["y"][i].as_f64();
                values.extend([
                    hs[i][next - 1].to_string(),
                    y.is_some().to_string(),
                    y.map_or("-".into(), |y| y.to_string()),
                ]);
            }
            assert_eq!(values, fixture(name), "{name}");
            last = Some(layout);
            settled = true;
            break;
        }
        assert!(settled, "{name}: measurements did not settle");
    }
}

#[test]
fn retained_measurements_and_transaction_anchor() {
    replay(|req| {
        if req["op"] == "editVirtual" {
            return req;
        }
        let mut heights = vec![];
        let mut ys = vec![];
        let top = req["scroll"].as_f64().unwrap();
        for (i, pane) in req["panes"].as_array().unwrap().iter().enumerate() {
            let mut y = None;
            for row in pane.as_array().unwrap() {
                let n = row["text"].as_str().unwrap().len();
                heights.push(20 * n.div_ceil([10, 20][i]));
                if row["next"] == true {
                    y = Some(row["y"].as_f64().unwrap() - top);
                }
            }
            ys.push(y);
        }
        json!({"heights":heights,"y":ys,"scroll":top})
    });
}
