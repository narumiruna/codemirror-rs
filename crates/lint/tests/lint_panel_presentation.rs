//! Capture with SHA-512-verified Lint 6.9.8, State 6.7.6, and View 6.44.0:
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/lint/tests/fixtures/lint_panel_presentation.mjs`

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use codemirror_lint::{
    Diagnostic, LintConfig, LintPanelKeyAction, LintPanelRowContent, LintPanelRowId, Severity,
    close_lint_panel, lint_panel_id, lint_panel_legacy_key_action, lint_panel_presentation, linter,
    marker_list_filter, open_lint_panel, set_diagnostics_for,
};
use codemirror_state::{
    Change, ChangeSet, Compartment, EditError, EditorSelection, EditorState, Extension, PHRASES,
    StateEffect, Transaction,
};
use codemirror_view::view::{
    EditorView, ScrollRect,
    keymap::KeyModifiers,
    panels::{
        Panel, PanelConfig, PanelContainerId, PanelEvent, PanelId, PanelLifecycle, PanelPlacement,
        SHOW_PANEL, active_panels, get_panel, panel_config, panel_covered_margins, panels,
    },
};

const SOURCE: &str = "😀 abcdef tail";
const EXTERNAL: PanelContainerId = PanelContainerId(1);

fn dispatch(view: &mut EditorView<()>, transaction: Transaction) {
    view.update(transaction, (), |_| (None, ())).unwrap();
}

fn effect(view: &mut EditorView<()>, effect: StateEffect) {
    dispatch(view, Transaction::default().with_effects([effect]));
}

fn remove_tail(view: &mut EditorView<()>) {
    dispatch(
        view,
        Transaction::new(ChangeSet::single(Change::new(12..16, "")).unwrap()),
    );
}

fn move_row(view: &mut EditorView<()>, code: u16) {
    let Some(LintPanelKeyAction::Select(transaction)) =
        lint_panel_legacy_key_action(view.state(), code, KeyModifiers::default())
    else {
        panic!("expected a selection transaction");
    };
    dispatch(view, transaction);
}

fn snapshot(view: &EditorView<()>, ids: &mut HashMap<LintPanelRowId, usize>) -> [String; 6] {
    let panel = lint_panel_presentation(view);
    let registered = get_panel(view.state(), lint_panel_id());
    assert_eq!(registered.is_some(), panel.is_some());
    let Some(panel) = panel else {
        return std::array::from_fn(|_| "-".to_owned());
    };
    assert_eq!(registered.unwrap().placement(), PanelPlacement::Bottom);
    let index = active_panels(view.state())
        .iter()
        .filter(|panel| panel.placement() == PanelPlacement::Bottom)
        .position(|panel| panel.id() == lint_panel_id())
        .unwrap();
    let place = match panel_config(view.state()).bottom_container {
        Some(EXTERNAL) => "external",
        None => "editor",
        _ => panic!("unexpected container"),
    };
    let mut id = |key: Option<LintPanelRowId>| {
        key.map_or_else(
            || "-".to_owned(),
            |key| {
                let next = ids.len() + 1;
                ids.entry(key).or_insert(next).to_string()
            },
        )
    };
    let rows = panel
        .rows
        .iter()
        .map(|row| {
            let message = match &row.content {
                LintPanelRowContent::Diagnostic(diagnostic) => &diagnostic.message,
                LintPanelRowContent::Empty(message) => message,
            };
            format!("{}:{message}", id(Some(row.id)))
        })
        .collect::<Vec<_>>()
        .join(",");
    [
        format!("{place}:{index}"),
        panel.list_label.clone(),
        panel.close_label.clone(),
        rows,
        id(panel.active_descendant),
        id(panel.reveal),
    ]
}

#[test]
fn replays_the_diagnostics_panel_presentation() {
    let phrases = Compartment::new();
    let containers = Compartment::new();
    let providers = Compartment::new();
    let translations = Arc::new(HashMap::from([
        ("Diagnostics".into(), "Problemas".into()),
        ("close".into(), "Cerrar".into()),
        ("No diagnostics".into(), "Sin problemas".into()),
    ]));
    let entries: HashMap<_, _> = ["a", "b", "c", "tail", "hidden"]
        .into_iter()
        .map(|message| {
            let range = if message == "tail" { 12..16 } else { 5..9 };
            (
                message,
                Arc::new(Diagnostic::new(range, Severity::Warning, message)),
            )
        })
        .collect();
    let manual = {
        let entries = entries.clone();
        Extension::group([
            SHOW_PANEL.of(Some(Panel::Custom {
                id: PanelId::new(),
                placement: PanelPlacement::Bottom,
            })),
            phrases.of(Extension::default()),
            containers.of(Extension::default()),
            marker_list_filter(move |diagnostics, _| {
                diagnostics
                    .iter()
                    .map(|d| entries[d.message.as_str()].clone())
                    .collect()
            }),
        ])
    };
    let auto = linter(
        None,
        LintConfig {
            marker_filter: Some(Arc::new(|mut diagnostics, _| {
                diagnostics.retain(|diagnostic| diagnostic.message != "hidden");
                diagnostics
            })),
            auto_panel: true,
            ..LintConfig::default()
        },
    );
    let mut view = EditorView::new(EditorState::with_extensions(SOURCE, manual).unwrap());
    let publish = |view: &mut EditorView<()>, keys: &[&str]| {
        let values = keys.iter().map(|key| (*entries[key]).clone()).collect();
        dispatch(view, set_diagnostics_for(view.state(), values));
    };
    let mut ids = HashMap::new();
    for row in include_str!("fixtures/lint_panel_presentation.tsv").lines() {
        let (step, expected) = row.split_once('\t').unwrap();
        match step {
            "bare" => {}
            "open-empty" | "reopen" => {
                let transaction = open_lint_panel(view.state()).unwrap();
                dispatch(&mut view, transaction);
            }
            "clear-empty" | "clear" | "keep-localized-empty" | "auto-clear" => {
                publish(&mut view, &[]);
            }
            "publish-abc" | "publish-same" => publish(&mut view, &["a", "b", "c"]),
            "next-row" => move_row(&mut view, 40),
            "independent-caret" => view.set_selection(EditorSelection::single(0, 0)).unwrap(),
            "reverse-rows" => publish(&mut view, &["c", "b", "a"]),
            "reparent" => effect(
                &mut view,
                containers.reconfigure(panels(PanelConfig {
                    top_container: None,
                    bottom_container: Some(EXTERNAL),
                })),
            ),
            "restore-parent" => effect(&mut view, containers.reconfigure(Extension::default())),
            "translate" | "same-map" => {
                effect(
                    &mut view,
                    phrases.reconfigure(PHRASES.of(translations.clone())),
                );
            }
            "equal-map" => effect(
                &mut view,
                phrases.reconfigure(PHRASES.of(Arc::new((*translations).clone()))),
            ),
            "restore-language" => effect(&mut view, phrases.reconfigure(Extension::default())),
            "close" => {
                let transaction = close_lint_panel(view.state()).unwrap();
                dispatch(&mut view, transaction);
            }
            "replace-view-state" => view.set_state(view.state().clone()),
            "append-row" => publish(&mut view, &["a", "tail"]),
            "select-tail" => move_row(&mut view, 35),
            "remove-active" | "auto-remove-range" => remove_tail(&mut view),
            "auto-initial" => view.set_state(
                EditorState::with_extensions(SOURCE, providers.of(auto.clone())).unwrap(),
            ),
            "auto-filtered" => publish(&mut view, &["hidden"]),
            "auto-show" => publish(&mut view, &["tail"]),
            "auto-uninstall" => effect(&mut view, providers.reconfigure(Extension::default())),
            "auto-reinstall" => effect(&mut view, providers.reconfigure(auto.clone())),
            "publish-closed" | "restore-active" | "auto-show-again" | "auto-show-reinstalled" => {
                publish(&mut view, &["a"]);
            }
            _ => panic!("unknown step: {step}"),
        }
        assert_eq!(snapshot(&view, &mut ids).join("\t"), expected, "{step}");
    }
}

#[test]
fn registers_mounts_and_closes_only_after_accepted_updates() {
    let mut view = EditorView::new(EditorState::new(SOURCE));
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    view.add_plugin(PanelLifecycle::new(view.state(), move |event| {
        sink.borrow_mut().push(event);
    }));
    let open = open_lint_panel(view.state()).unwrap();
    assert!(
        view.update_checked(
            open.clone(),
            (),
            |_| Err(EditError::InvalidRange),
            |_| (None, ())
        )
        .is_err()
    );
    assert!(events.borrow().is_empty());
    assert!(lint_panel_presentation(&view).is_none());

    dispatch(&mut view, open);
    assert!(matches!(&events.borrow()[..], [PanelEvent::Mounted(slot)]
        if slot.panel.id() == lint_panel_id() && slot.panel.placement() == PanelPlacement::Bottom));
    let measured = Some(ScrollRect {
        left: 0.0,
        top: 80.0,
        right: 100.0,
        bottom: 100.0,
    });
    assert_eq!(
        panel_covered_margins(view.state(), None, measured)
            .unwrap()
            .bottom,
        Some(80.0)
    );

    let close = close_lint_panel(view.state()).unwrap();
    dispatch(&mut view, close);
    assert!(
        matches!(&events.borrow()[1..], [PanelEvent::Destroyed(slot)]
        if slot.panel.id() == lint_panel_id())
    );
    assert!(panel_covered_margins(view.state(), None, measured).is_none());
}
