use codemirror_rs::{
    lint::{
        LintPanelRowContent, Severity,
        utf16::batch::{
            self, Diagnostic,
            gutter::lint_gutter,
            marker_filter,
            panel::{auto_panel, get_lint_panel},
        },
    },
    utf16::{
        ChangeSpec, EditorSelection, EditorState, Extension, TextInput, TransactionChanges,
        TransactionSpec, view::EditorView,
    },
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn text(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn label(d: &Diagnostic) -> String {
    String::from_utf16(&d.message).unwrap()
}
fn point(pos: isize, message: &str) -> Arc<Diagnostic> {
    Arc::new(Diagnostic::point(pos, Severity::Error, text(message)))
}

#[test]
fn signed_source_points_match_browser_markers_and_filtered_publications() {
    for line in include_str!("fixtures/lint_signed_points.jsonl").lines() {
        let pin: Value = serde_json::from_str(line).unwrap();
        let mode = pin["mode"].as_str().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let gutter = Arc::new(Mutex::new(Vec::new()));
        let mut list = vec![point(-1, "a")];
        if ["same", "mixed", "drop", "gutter", "gutter-filter"].contains(&mode) {
            list.push(point(-1, "b"));
        }
        if ["mixed", "drop", "gutter", "gutter-filter"].contains(&mode) {
            list.extend([point(0, "z"), point(4, "p")]);
        } else if mode == "first-4" {
            list.push(point(4, "p"))
        }
        let body = received.clone();
        let drop_before = mode == "drop";
        let mut extensions = vec![
            auto_panel(true),
            marker_filter(move |ds, _| {
                body.lock().unwrap().push(
                    ds.iter()
                        .map(|d| json!([d.range.start, d.range.end, label(d)]))
                        .collect::<Vec<_>>(),
                );
                Ok(ds
                    .into_iter()
                    .filter(|d| !drop_before || d.unit_range().is_some())
                    .collect())
            }),
        ];
        if mode.starts_with("gutter") {
            let events = gutter.clone();
            let drop_before = mode == "gutter-filter";
            extensions.push(lint_gutter(Some(Arc::new(move |ds, _| {
                events
                    .lock()
                    .unwrap()
                    .push(ds.iter().map(|d| label(d)).collect::<Vec<_>>());
                ds.into_iter()
                    .filter(|d| !drop_before || d.unit_range().is_some())
                    .collect()
            }))));
        }
        let doc = text("?at line 1 column 0");
        let state = EditorState::new_with_extensions(
            TextInput::Units(&doc),
            EditorSelection::single(0, 0),
            Extension::group(extensions),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        for row in pin["rows"].as_array().unwrap() {
            let step = row["step"].as_str().unwrap();
            let publication = match step {
                "set" => Some(list.clone()),
                "replace-list" => Some(vec![point(0, "valid")]),
                "clear" => Some(vec![]),
                _ => None,
            };
            let result = if let Some(ds) = publication {
                let plan = batch::set_diagnostics(view.state(), ds).unwrap();
                view.dispatch(&[plan.as_spec()]).map(|_| ())
            } else if step == "next" {
                if let Some(plan) = batch::next_diagnostic(view.state()).unwrap() {
                    view.dispatch(&[plan.as_spec()]).unwrap();
                }
                Ok(())
            } else {
                let (from, to, ins) = match step {
                    "tail" => (doc.len(), doc.len(), "t"),
                    "insert" => (0, 0, "aa"),
                    "delete" => (0, 6, ""),
                    _ => panic!("{step}"),
                };
                let units = text(ins);
                view.dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: from..to,
                        insert: TextInput::Units(&units),
                    }])),
                    ..Default::default()
                }])
                .map(|_| ())
            };
            let mut visible = Vec::new();
            batch::for_each_diagnostic(view.state(), |r, d| {
                if step != "replace-list" {
                    assert!(list.iter().any(|source| Arc::ptr_eq(source, &d)));
                }
                visible.push(json!([
                    label(&d),
                    r.start,
                    r.end,
                    d.range.start,
                    d.range.end
                ]));
            })
            .unwrap();
            let panel = get_lint_panel(&view);
            let labels = panel
                .into_iter()
                .flat_map(|p| {
                    p.presentation().rows.iter().map(|r| match &r.content {
                        LintPanelRowContent::Diagnostic(d) => label(d),
                        LintPanelRowContent::Empty(msg) => String::from_utf16(msg).unwrap(),
                    })
                })
                .collect::<Vec<_>>();
            assert_eq!(
                json!({"step":step,"err":result.err().map(|_|"RangeError"),"count":batch::diagnostic_count(view.state()).unwrap(),"visible":visible,"panel":panel.is_some(),"labels":labels,"selected":view.state().selection().main().head()}),
                *row,
                "{mode}/{step}"
            );
        }
        assert_eq!(
            json!(*received.lock().unwrap()),
            pin["received"],
            "{mode} body filter"
        );
        assert_eq!(
            json!(*gutter.lock().unwrap()),
            pin["gutter"],
            "{mode} gutter filter"
        );
    }
}
