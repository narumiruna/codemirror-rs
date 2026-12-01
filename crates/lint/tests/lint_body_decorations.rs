use std::sync::Arc;

use codemirror_lint::{
    Diagnostic, LintConfig, Severity, lint_diagnostic_decorations, linter, set_diagnostics,
};
use codemirror_state::{Change, ChangeSet, EditorState, Extension, RangeValue, Transaction};
use codemirror_view::view::decorations::DecorationKind;

#[test]
fn lint_body_decorations_match_pinned_chromium() {
    let mut state = EditorState::with_extensions(
        "😀ab c\nz",
        linter(
            None,
            LintConfig {
                marker_filter: Some(Arc::new(|mut items, _| {
                    items.retain(|item| item.mark_class.as_deref() != Some("hidden"));
                    items
                })),
                ..Default::default()
            },
        ),
    )
    .unwrap();
    let change =
        |range, insert| Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap());
    let publish = || {
        set_diagnostics(
            [
                (5..7, Severity::Error, "inner important"),
                (4..8, Severity::Warning, "outer"),
                (6..6, Severity::Info, "point-class-ignored"),
                (8..9, Severity::Hint, "newline-class-ignored"),
                (9..10, Severity::Info, ""),
                (0..4, Severity::Error, "hidden"),
            ]
            .into_iter()
            .map(|(range, severity, class)| {
                let mut diagnostic = Diagnostic::new(range, severity, class);
                diagnostic.mark_class = Some(class.into());
                diagnostic
            })
            .collect(),
        )
    };
    let steps = [
        ("initial", None),
        ("publish", Some(publish())),
        ("insert at overlap edge", Some(change(5..5, "é"))),
        ("insert at point", Some(change(8..8, "!"))),
        ("delete through point", Some(change(7..9, ""))),
        (
            "disable",
            Some(Transaction::default().with_effects([Extension::default().reconfigure()])),
        ),
    ];
    let expected = include_str!("fixtures/lint_body_decorations.tsv").lines();
    assert_eq!(steps.len(), expected.clone().count());
    for ((step, transaction), expected) in steps.into_iter().zip(expected) {
        if let Some(transaction) = transaction {
            state.update(transaction).unwrap();
        }
        let decorations = lint_diagnostic_decorations(&state);
        let marks = decorations.iter(0).map(|range| {
            let (class, inclusive_start, inclusive_end) = match range.value.kind() {
                DecorationKind::Mark(mark) => {
                    (mark.class(), mark.start_side() < 0, mark.end_side() > 0)
                }
                DecorationKind::Widget { widget, spec } => {
                    assert!(!spec.block && spec.side == 0);
                    (*widget, false, false)
                }
                _ => panic!("unexpected lint decoration: {:?}", range.value),
            };
            format!(
                "{},{},{class},{inclusive_start},{inclusive_end}",
                range.from, range.to
            )
        });
        let actual: Vec<_> = std::iter::once(step.to_owned()).chain(marks).collect();
        assert_eq!(actual.join("\t"), expected, "{step}");
    }
}
