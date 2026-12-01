//! Replay `fixtures/lint_decoration_layers.mjs` with the pinned Chromium runner.

use codemirror_lint::{
    Diagnostic, Severity, extension, lint_diagnostic_decorations, set_diagnostics,
};
use codemirror_state::{Change, ChangeSet, EditorSelection, EditorState, Transaction};
use codemirror_view::view::decorations::{Decoration, DecorationKind};

#[test]
fn lint_body_decorations_keep_mapped_layers_and_identities() {
    let mut state = EditorState::with_extensions("😀aabb tail", extension()).unwrap();
    let publish = |end, point| {
        set_diagnostics(vec![
            Diagnostic::new(4..end, Severity::Warning, "span"),
            Diagnostic::new(point..point, Severity::Error, "point"),
        ])
    };
    let change =
        |range, insert| Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap());
    let steps = [
        ("publish", publish(13, 6)),
        (
            "move cursor",
            Transaction::default().with_selection(EditorSelection::single(4, 4)),
        ),
        ("remove overlap edge", change(4..6, "")),
        ("insert at point", change(4..4, "é")),
        ("republish", publish(13, 4)),
    ];

    let mut identities: Vec<Decoration<&str>> = Vec::new();
    let mut actual = Vec::new();
    for (step, transaction) in steps {
        state.update(transaction).unwrap();
        let mut row = vec![step.to_owned()];
        lint_diagnostic_decorations(&state).as_range_set().between(
            0,
            state.text().len(),
            |range| {
                let kind = match range.value.kind() {
                    DecorationKind::Mark(_) => "mark",
                    DecorationKind::Widget { .. } => "point",
                    other => panic!("unexpected decoration: {other:?}"),
                };
                let id = identities
                    .iter()
                    .position(|before| before.same_instance(&range.value))
                    .unwrap_or_else(|| {
                        identities.push(range.value.clone());
                        identities.len() - 1
                    })
                    + 1;
                row.push(format!("{}:{}:{kind}:{id}", range.from, range.to));
                true
            },
        );
        actual.push(row.join("\t"));
    }
    let expected: Vec<_> = include_str!("fixtures/lint_decoration_layers.tsv")
        .lines()
        .collect();
    assert_eq!(actual, expected);
}
