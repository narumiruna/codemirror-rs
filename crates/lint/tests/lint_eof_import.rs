//! EOF replay from SHA-512-verified @codemirror/lint 6.9.8, @codemirror/state
//! 6.7.6, and @codemirror/view 6.44.0. Capture with
//! `capture_browser_fixture.mjs` and `fixtures/lint_eof_import.mjs`.

use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

use codemirror_lint::{
    Action, Diagnostic, LintPanelRowContent, LintRun, LintState, Severity, Utf16Diagnostic,
    diagnostic_count, for_each_diagnostic, import_utf16_diagnostics, lint_diagnostic_decorations,
    lint_gutter, lint_gutter_markers, lint_hover_tooltip, lint_panel_presentation, lint_tooltip_at,
    open_lint_panel, plan_lint_gutter_tooltip_at, plan_lint_panel_button,
    plan_lint_panel_row_selection, set_diagnostics_for, set_shared_diagnostics_for,
};
use codemirror_state::{
    AnnotationType, Assoc, EditError, EditorSelection, EditorState, RangeValue, Text, Transaction,
};
use codemirror_view::view::{
    EditorView,
    decorations::DecorationKind,
    tooltips::{HoverSession, HoverSide, HoverTarget, Tooltip},
};

const FIXTURE: &str = include_str!("fixtures/lint_eof_import.tsv");

fn dispatch(view: &mut EditorView<()>, tr: Transaction) {
    view.update(tr, (), |_| (None, ())).unwrap();
}

fn bytes(range: Range<usize>) -> String {
    format!("{}:{}", range.start, range.end)
}

#[test]
fn imported_eof_diagnostics_follow_pinned_geometry_and_lifetime() {
    for (name, doc, units, original_bytes) in [
        ("overlong tail", "😀tail", 2..20, 4..8),
        ("exact tail", "😀tail", 2..6, 4..8),
        ("overlong EOF point", "😀tail", 6..20, 8..8),
        ("overlong final break", "😀\n", 2..20, 4..5),
    ] {
        let observed = AnnotationType::new();
        let capture = observed.clone();
        let mut d = Utf16Diagnostic::new(units.clone(), Severity::Warning, name);
        d.mark_class = Some("eof-import".into());
        d.actions.push(Action::new("Fix", move |state, range| {
            assert!(state.text().is_valid_range(range.clone()));
            Ok(Transaction::default().with_annotation(capture.of(bytes(range))))
        }));
        let state = EditorState::with_extensions(doc, lint_gutter(Default::default())).unwrap();
        let mut view = EditorView::new(state);
        assert!(LintState::get(view.state()).is_none());
        let publish = import_utf16_diagnostics(view.state(), vec![d]).unwrap();
        dispatch(&mut view, publish);
        let open = open_lint_panel(view.state()).unwrap();
        dispatch(&mut view, open);
        let row = &lint_panel_presentation(&view).unwrap().rows[0];
        let LintPanelRowContent::Diagnostic(d) = &row.content else {
            panic!("missing diagnostic row");
        };
        let (id, diagnostic) = (row.id, d.clone());
        assert_eq!(diagnostic.range, original_bytes);
        assert_eq!(diagnostic.message, name);
        let mut gutter = plan_lint_gutter_tooltip_at(view.state(), 0)
            .unwrap()
            .unwrap();
        assert_eq!(
            gutter.tooltip().diagnostics[0].source_utf16_range(),
            Some(units)
        );

        let hover = lint_hover_tooltip();
        let hit = HoverTarget {
            pos: original_bytes.start,
            side: HoverSide::After,
        };
        let mut session = HoverSession::default();
        let request = session.activate_hover(view.state(), hit, Some(hover), None)[0];
        let span = lint_tooltip_at(view.state(), hit.pos, Assoc::After)
            .unwrap()
            .unwrap()
            .range;
        let mut tip = Tooltip::new(span.start);
        tip.end = Some(span.end);
        let effect = session.complete(view.state(), request, vec![tip]).unwrap();
        dispatch(&mut view, Transaction::default().with_effects([effect]));

        let action_result = |tr: Option<Transaction>| {
            tr.and_then(|tr| tr.annotation(&observed).cloned())
                .unwrap_or_else(|| "-".into())
        };
        let mut panel_action = "-".to_owned();
        let now = Instant::now();
        let mut steps = 0;
        for line in FIXTURE.lines().filter(|line| line.starts_with(name)) {
            let step = line.split('\t').nth(1).unwrap();
            let mut gutter_action = "-".to_owned();
            match step {
                "published" => (),
                "append" => {
                    let len = view.state().text().len();
                    let change = view.state().changes([(len..len, "!")]).unwrap();
                    dispatch(&mut view, Transaction::new(change));
                }
                "select + press" => {
                    if let Some(select) = plan_lint_panel_row_selection(&view, id) {
                        dispatch(&mut view, select);
                    }
                    panel_action =
                        action_result(plan_lint_panel_button(&view, id, 0, now).unwrap());
                    gutter_action =
                        action_result(gutter.plan_action(view.state(), 0, 0, now).unwrap());
                }
                "delete suffix" => {
                    let range = original_bytes.start..view.state().text().len();
                    let change = view.state().changes([(range, "")]).unwrap();
                    dispatch(&mut view, Transaction::new(change));
                    if diagnostic_count(view.state()) == 0 {
                        let later = now + Duration::from_millis(100);
                        assert!(
                            plan_lint_panel_button(&view, id, 0, later)
                                .unwrap()
                                .is_none()
                        );
                        assert!(
                            gutter
                                .plan_action(view.state(), 0, 0, later)
                                .unwrap()
                                .is_none()
                        );
                    }
                }
                _ => panic!("unknown step {step}"),
            }
            let state = view.state();
            let count = diagnostic_count(state);
            let mut marks = Vec::new();
            for range in lint_diagnostic_decorations(state).iter(0) {
                let kind = match range.value.kind() {
                    DecorationKind::Mark(mark) => {
                        assert_eq!(mark.class(), "cm-lintRange cm-lintRange-warning eof-import");
                        if mark.end_side() > 0 {
                            "inclusive"
                        } else {
                            "mark"
                        }
                    }
                    DecorationKind::Widget { .. } => "point",
                    _ => panic!("unexpected decoration"),
                };
                marks.push(format!("{}:{kind}", bytes(range.from..range.to)));
            }
            let mut reports = Vec::new();
            for_each_diagnostic(state, |entry| {
                assert!(Arc::ptr_eq(&entry.diagnostic, &diagnostic));
                reports.push(format!(
                    "{}:{}",
                    bytes(entry.diagnostic.source_utf16_range().unwrap()),
                    bytes(entry.range)
                ));
            });
            let panel = lint_panel_presentation(&view).unwrap();
            let selected = u8::from(panel.active_descendant == Some(id));
            let retained = u8::from(panel.rows[0].id == id);
            let selection = state.selection().main();
            let selection = format!("{}:{}", selection.anchor(), selection.head());
            let active = hover.active(state).unwrap();
            let tip = active
                .tooltips()
                .first()
                .map_or_else(|| "-".into(), |tip| bytes(tip.pos..tip.end.unwrap()));
            let gutter = u8::from(!lint_gutter_markers(state).unwrap().is_empty());
            let list = |items: Vec<String>| {
                if items.is_empty() {
                    "-".into()
                } else {
                    items.join(",")
                }
            };
            let (marks, reports) = (list(marks), list(reports));
            assert_eq!(
                format!(
                    "{name}\t{step}\t{count}\t{marks}\t{reports}\t{retained}\t{selected}\t{selection}\t{tip}\t{gutter}\t{panel_action}\t{gutter_action}"
                ),
                line
            );
            steps += 1;
        }
        assert_eq!(steps, 4, "{name}");
    }
}

fn imported(state: &EditorState, range: Range<usize>) -> Result<Transaction, EditError> {
    import_utf16_diagnostics(
        state,
        vec![Utf16Diagnostic::new(range, Severity::Warning, "import")],
    )
}

#[test]
fn import_validates_units_and_keeps_native_and_scoped_publications_strict() {
    let mut state =
        EditorState::with_extensions("😀tail", lint_gutter(Default::default())).unwrap();
    for bad in [1..2, 0..1, 7..20, Range { start: 4, end: 3 }] {
        assert_eq!(imported(&state, bad).unwrap_err(), EditError::InvalidRange);
    }
    let checked = imported(&state, 2..usize::MAX).unwrap();
    state.update(checked).unwrap();
    let source = LintState::get(&state)
        .unwrap()
        .panel_diagnostics()
        .remove(0);
    assert_eq!(source.source_utf16_range(), Some(2..usize::MAX));
    assert_eq!(source.range, 4..8);

    let native = set_shared_diagnostics_for(&state, vec![source]);
    state.update(native).unwrap();
    let append = state.changes([(8..8, "!")]).unwrap();
    state.update(Transaction::new(append)).unwrap();
    for_each_diagnostic(&state, |d| assert_eq!(d.range, 4..8));
    assert_eq!(diagnostic_count(&state), 1);

    let overlong = || Diagnostic::new(4..20, Severity::Warning, "native");
    for native in [
        set_diagnostics_for(&state, vec![overlong()]),
        set_shared_diagnostics_for(&state, vec![Arc::new(overlong())]),
    ] {
        state.update(native).unwrap();
        assert_eq!(diagnostic_count(&state), 0);
        assert!(lint_gutter_markers(&state).unwrap().is_empty());
    }
    let mut run = LintRun::start(&state).unwrap();
    run.restrict_to(4..8);
    let outside_scope = Diagnostic::new(4..9, Severity::Warning, "outside scope");
    state.update(run.finish(vec![outside_scope])).unwrap();
    assert_eq!(diagnostic_count(&state), 0);
    assert!(lint_gutter_markers(&state).unwrap().is_empty());
}

#[test]
fn import_uses_stored_lines_and_does_not_rebase_prepared_geometry() {
    for (text, units) in [
        (Text::new("😀\r\nx"), 3..4),
        (Text::from_lines(&["😀\r\nx"]), 4..5),
    ] {
        let mut state = EditorState::create_from_text(text, None, Default::default()).unwrap();
        let import = imported(&state, units.clone()).unwrap();
        state
            .update(import.with_selection(EditorSelection::single(4, 4)))
            .unwrap();
        for_each_diagnostic(&state, |d| {
            assert_eq!(d.range, 6..7);
            assert_eq!(d.diagnostic.source_utf16_range(), Some(units.clone()));
        });
        assert_eq!(diagnostic_count(&state), 1);
    }

    let mut state = EditorState::new("😀tail");
    let prepared = imported(&state, 2..20).unwrap();
    let change = state.changes([(0..8, "same len")]).unwrap();
    state.update(prepared.clone().with_changes(change)).unwrap();
    assert_eq!(
        diagnostic_count(&state),
        0,
        "publication with a document edit"
    );
    state.update(prepared).unwrap();
    assert_eq!(
        diagnostic_count(&state),
        0,
        "the source text differs despite equal length"
    );
}
