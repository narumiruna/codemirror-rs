//! Next/Previous Diagnostic replay against pinned `@codemirror/lint` 6.9.8.
//! Recapture from the repository root with
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/lint/tests/fixtures/lint_navigation_cr_separator.mjs`.

use codemirror_lint::{
    Diagnostic, Severity, extension, next_diagnostic, previous_diagnostic, set_diagnostics,
};
use codemirror_state::{EditorState, Extension, LINE_SEPARATOR};

#[test]
fn navigation_treats_short_runs_of_configured_cr_as_points() {
    let rows: Vec<_> = include_str!("fixtures/lint_navigation_cr_separator.tsv")
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>().try_into().unwrap())
        .collect();
    let mut mismatches = Vec::new();
    for case in rows.chunks(4) {
        let [policy, count, ..]: [&str; 6] = case[0];
        let separator = match policy {
            "cr" => LINE_SEPARATOR.of("\r".to_owned()),
            "lf" => LINE_SEPARATOR.of("\n".to_owned()),
            "default" => Extension::default(),
            _ => panic!("unknown separator policy {policy}"),
        };
        let prefix = "😀x";
        let count_bytes = count.parse().unwrap();
        let from = prefix.len();
        let to = from + count_bytes;
        let mut state = EditorState::with_extensions(
            format!("{prefix}{}yz", "\r".repeat(count_bytes)),
            Extension::group([extension(), separator]),
        )
        .unwrap();
        state
            .update(set_diagnostics(vec![
                Diagnostic::new(from..to, Severity::Warning, "line breaks"),
                Diagnostic::new(to..to + 2, Severity::Warning, "tail"),
            ]))
            .unwrap();
        for [_, _, command, handled, anchor, head] in case {
            let transaction = match *command {
                "next" => next_diagnostic(&state),
                "previous" => previous_diagnostic(&state),
                _ => panic!("unknown command {command}"),
            };
            assert_eq!(
                transaction.is_some(),
                *handled == "1",
                "{policy}/{count} {command}"
            );
            if let Some(transaction) = transaction {
                assert!(transaction.scroll_into_view());
                state.update(transaction).unwrap();
            }
            let selection = state.selection().main();
            let actual = (selection.anchor(), selection.head());
            let expected = (anchor.parse().unwrap(), head.parse().unwrap());
            if actual != expected {
                mismatches.push(format!(
                    "{policy}/{count} {command}: {actual:?} != {expected:?}"
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
