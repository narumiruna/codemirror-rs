use std::{collections::HashMap, sync::Arc};

use codemirror_rs::{
    lint::{
        Severity,
        utf16::batch::{
            Diagnostic, diagnostic_count, extension, marker_filter,
            panel::{
                auto_panel, close_lint_panel, get_lint_panel, lint_panel_id, lint_panel_open,
                lint_panel_selection, open_lint_panel, select_panel_diagnostic,
            },
            set_diagnostics,
        },
    },
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
        view::{EditorView, TransactionStep, panels::panel_groups},
    },
};
use serde_json::{Value, json};

#[test]
fn replay_pinned_diagnostics_panel_lifecycle() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/utf16_lint_panel.jsonl")).unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(fixture["lines"].clone()).unwrap();
    let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let diagnostics: HashMap<_, Arc<_>> = fixture["diagnostics"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, spec)| {
            let (from, to, message) = serde_json::from_value(spec.clone()).unwrap();
            (
                name.as_str(),
                Arc::new(Diagnostic::new(from..to, Severity::Warning, message)),
            )
        })
        .collect();
    let lint = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        lint.of(extension()),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let mut previous = None;
    for (i, step) in fixture["steps"].as_array().unwrap().iter().enumerate() {
        let op = &step["op"];
        let name = op[0].as_str().unwrap();
        let label = format!("{i}: {op}");
        let mut handled = None;
        match name {
            "initial" => {}
            "open" => {
                if let Some(plan) = open_lint_panel(view.state()).unwrap() {
                    let candidate = view.state().prepare_transaction(&[plan.as_spec()]).unwrap();
                    let step = TransactionStep::apply(candidate).unwrap();
                    assert!(lint_panel_open(&step.transaction().state).unwrap());
                    assert!(get_lint_panel(&view).is_none(), "{label}: not adopted yet");
                    view.update([step]).unwrap();
                }
                handled = Some(true);
            }
            "close" => {
                let plan = close_lint_panel(view.state()).unwrap();
                handled = Some(plan.is_some());
                if let Some(plan) = plan {
                    view.dispatch(&[plan.as_spec()]).unwrap();
                }
            }
            "publish" => {
                let batch = op[1]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|name| diagnostics[name.as_str().unwrap()].clone())
                    .collect();
                let plan = set_diagnostics(view.state(), batch).unwrap();
                view.dispatch(&[plan.as_spec()]).unwrap();
            }
            "select" => {
                let expected = &diagnostics[op[1].as_str().unwrap()];
                let row = get_lint_panel(&view)
                    .unwrap()
                    .rows()
                    .iter()
                    .find(|row| Arc::ptr_eq(row, expected))
                    .unwrap();
                let plan = select_panel_diagnostic(view.state(), row).unwrap().unwrap();
                assert!(plan.scroll_into_view, "{label}");
                view.dispatch(&[plan.as_spec()]).unwrap();
                let selected = lint_panel_selection(view.state()).unwrap().unwrap();
                assert!(Arc::ptr_eq(&selected.diagnostic, expected), "{label}");
                assert_eq!(
                    json!([selected.anchor, selected.head]),
                    step["selection"],
                    "{label}"
                );
            }
            "edit" => {
                let (from, to, insert): (usize, usize, Vec<u16>) =
                    serde_json::from_value(json!([op[1], op[2], op[3]])).unwrap();
                view.dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: from..to,
                        insert: TextInput::Units(&insert),
                    }])),
                    ..Default::default()
                }])
                .unwrap();
            }
            "configure" => {
                let extensions = match op[1].as_str().unwrap() {
                    "off" => Extension::group([]),
                    mode @ ("hide-all" | "only-unit") => {
                        let keep = mode == "only-unit";
                        let unit = diagnostics["unit"].clone();
                        let point = diagnostics["point"].clone();
                        Extension::group([
                            auto_panel(false),
                            auto_panel(true),
                            marker_filter(move |mut list, _| {
                                list.retain(|d| {
                                    keep && (Arc::ptr_eq(d, &unit) || Arc::ptr_eq(d, &point))
                                });
                                Ok(list)
                            }),
                        ])
                    }
                    mode => panic!("unknown configuration {mode}"),
                };
                view.dispatch(&[TransactionSpec {
                    effects: &[lint.reconfigure(extensions)],
                    ..Default::default()
                }])
                .unwrap();
            }
            _ => panic!("unknown operation {name}"),
        }
        let panel = get_lint_panel(&view);
        let current = panel.map(std::ptr::from_ref);
        let lifecycle = match (previous, current) {
            (_, None) => "closed",
            (Some(previous), Some(current)) if previous == current => "retained",
            _ => "mounted",
        };
        previous = current;
        let groups = panel_groups(&view);
        assert!(groups.top.is_empty(), "{label}");
        assert_eq!(
            groups.bottom,
            panel.iter().map(|_| lint_panel_id()).collect::<Vec<_>>(),
            "{label}"
        );
        assert_eq!(
            lint_panel_open(view.state()).unwrap(),
            panel.is_some(),
            "{label}"
        );
        let rows = panel.map(|panel| {
            if panel.rows().is_empty() {
                // The browser renders a placeholder for the host's empty row list.
                vec!["No diagnostics".encode_utf16().collect::<Vec<_>>()]
            } else {
                panel.rows().iter().map(|row| row.message.clone()).collect()
            }
        });
        let state = view.state();
        let selected = lint_panel_selection(state)
            .unwrap()
            .map(|row| row.diagnostic.message.clone());
        let main = state.selection().main();
        assert_eq!(
            json!({"op": op, "handled": handled, "lifecycle": lifecycle, "rows": rows,
            "selected": selected, "selection": [main.anchor(), main.head()], "count": diagnostic_count(state).unwrap()}),
            *step,
            "{label}"
        );
    }
}
