//! Replay alignment spacers before and after edits in pinned @codemirror/merge.

use codemirror_merge::{MergePaneGeometry, MergeSpacer, MergeView, MergeViewConfig, Side};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn installed_spacers_track_accepted_edits_as_in_pinned_merge() {
    for line in include_str!("fixtures/merge_spacer_mapping.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let edited = byte(&row["edited"]);
        let sides = [Side::A, Side::B];
        let [a, b] = [0, 1].map(|i| EditorState::new(doc(&row["initial"][i])));
        let mut merge = MergeView::new(a, b, MergeViewConfig::default()).unwrap();
        let panes = [0, 1].map(|i| MergePaneGeometry {
            document_top: if i == edited { 0.0 } else { 6.0 },
            content_height: if i == edited { 80.0 } else { 140.0 },
            viewport_start: 0,
            spacers: &[],
        });
        let mut installed = merge
            .plan_alignment(panes, |side, at| {
                let line = merge.state(side).text().line_at(at)?;
                Some((line.number - 1) as f64 * 20.0)
            })
            .unwrap()
            .map(Option::unwrap_or_default);
        assert_eq!(
            installed,
            read_spacers(&row["initial"]),
            "{name}: initial plan"
        );
        for step in row["steps"].as_array().unwrap() {
            let changes = ChangeSet::new(
                step["changes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|change| {
                        Change::new(
                            byte(&change[0])..byte(&change[1]),
                            change[2].as_str().unwrap(),
                        )
                    })
                    .collect(),
            )
            .unwrap();
            let side = sides[edited];
            let desc = changes.desc(merge.state(side).text().len()).unwrap();
            merge.dispatch(side, Transaction::new(changes)).unwrap();
            let text = merge.state(side).text();
            installed[edited].retain_mut(|spacer| {
                if let Some(mapped) = spacer.map(&desc, text) {
                    *spacer = mapped;
                    true
                } else {
                    false
                }
            });
            assert_eq!(
                installed,
                read_spacers(&step["panes"]),
                "{name}: mapped plan"
            );
            for (i, side) in sides.into_iter().enumerate() {
                assert_eq!(
                    merge.state(side).text().as_str(),
                    doc(&step["panes"][i]),
                    "{name}: pane {i}"
                );
            }
        }
    }
}

#[test]
fn viewport_resync_counts_recorded_and_content_crlf_as_in_pinned_merge() {
    for line in include_str!("fixtures/merge_alignment_text_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let (first, second) = ("😀 lead", "second");
        let tail =
            "x".repeat(byte(&row["width"]) - first.encode_utf16().count() - second.len() - 2);
        let text = if row["contentCRLF"] == true {
            Text::from_lines(&[&format!("{first}\r\n{second}"), &tail])
        } else {
            Text::new(format!("{first}\r\n{second}\r\n{tail}"))
        };
        let state = EditorState::from_text(text);
        let merge = MergeView::new(state.clone(), state, MergeViewConfig::default()).unwrap();
        let panes = [0, 1].map(|i| MergePaneGeometry {
            document_top: 0.0,
            content_height: row["contentHeight"][i].as_f64().unwrap(),
            viewport_start: byte(&row["viewport"]),
            spacers: &[],
        });
        let mut query = Vec::new();
        let actual = merge
            .plan_alignment(panes, |side, at| {
                let index = usize::from(side == Side::B);
                let top = if at == 0 { 0 } else { [35, 20][index] };
                query.push(json!([index, at, top]));
                Some(f64::from(top))
            })
            .unwrap_or_else(|| panic!("{name}: invalid plan"))
            .map(Option::unwrap_or_default);
        assert_eq!(json!(query), row["query"], "{name}: measurement positions");
        assert_eq!(
            actual,
            [0, 1].map(|i| spacers(&row["spacers"][i])),
            "{name}"
        );
    }
}

#[test]
fn mapped_spacers_cannot_split_recorded_crlf() {
    let spacer = MergeSpacer {
        position: 2,
        height: 20.0,
        after: false,
    };
    let change = ChangeSet::single(Change::new(2..2, "\n"))
        .unwrap()
        .desc(3)
        .unwrap();
    assert_eq!(spacer.map(&change, &Text::new("a\r\nx")), None);
    assert_eq!(spacer.map(&change, &Text::new("bad length")), None);
    assert_eq!(
        spacer.map(&change, &Text::from_lines(&["a\r\nx"])),
        Some(spacer)
    );
}

#[test]
fn alignment_rejects_geometry_inside_crlf_before_measuring() {
    let merge = MergeView::new(
        EditorState::new("a\r\nb"),
        EditorState::new("a\r\nb"),
        MergeViewConfig::default(),
    )
    .unwrap();
    let invalid = MergeSpacer {
        position: 2,
        height: 20.0,
        after: false,
    };
    let pane = MergePaneGeometry {
        document_top: 0.0,
        content_height: 40.0,
        viewport_start: 0,
        spacers: &[],
    };
    for geometry in [
        MergePaneGeometry {
            viewport_start: 2,
            ..pane
        },
        MergePaneGeometry {
            spacers: &[invalid],
            ..pane
        },
    ] {
        assert!(
            merge
                .plan_alignment([pane, geometry], |_, _| panic!(
                    "invalid CRLF geometry was measured"
                ))
                .is_none()
        );
    }
}

fn doc(row: &Value) -> &str {
    row["doc"].as_str().unwrap()
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn read_spacers(panes: &Value) -> [Vec<MergeSpacer>; 2] {
    [0, 1].map(|i| spacers(&panes[i]["spacers"]))
}

fn spacers(value: &Value) -> Vec<MergeSpacer> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| MergeSpacer {
            position: byte(&entry[0]),
            height: entry[1].as_f64().unwrap(),
            after: entry[2].as_bool().unwrap(),
        })
        .collect()
}
