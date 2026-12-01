use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Transaction,
    lint::{
        Diagnostic, LintConfig, LintState, Severity, close_lint_panel, lint_panel_active_mark,
        linter, open_lint_panel, select_diagnostic, set_diagnostics_for,
    },
    theme_one_dark::{
        Color, dark_appearance, dark_appearance_enabled, lint_active_range_background,
        one_dark_highlighting, one_dark_theme,
    },
};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn stock_lint_active_range_background_tracks_appearance() {
    let mut rows = include_str!("fixtures/one_dark_lint_range_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    let doc = setup["doc"].as_str().unwrap();
    let appearance = Compartment::new();
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            linter(None, LintConfig::default()),
            appearance.of(Extension::default()),
        ]),
    )
    .unwrap();
    let diagnostics = setup["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            Diagnostic::new(
                offset(&item[0])..offset(&item[1]),
                Severity::Warning,
                item[2].as_str().unwrap(),
            )
        })
        .collect();
    state
        .update(set_diagnostics_for(&state, diagnostics))
        .unwrap();

    for row in rows {
        let name = row["name"].as_str().unwrap();
        let reconfigure =
            |extension| Transaction::default().with_effects([appearance.reconfigure(extension)]);
        let transaction = match name {
            "before-open" => None,
            "light" => open_lint_panel(&state),
            "dark-only" => Some(reconfigure(dark_appearance())),
            "one-dark" => Some(reconfigure(one_dark_theme())),
            "point-row" | "range-row" => {
                let diagnostic = LintState::get(&state)
                    .unwrap()
                    .panel_diagnostics()
                    .into_iter()
                    .find(|diagnostic| Some(diagnostic.message.as_str()) == row["row"].as_str())
                    .unwrap();
                select_diagnostic(&state, &diagnostic)
            }
            "cursor-away" => {
                Some(Transaction::default().with_selection(EditorSelection::single(0, 0)))
            }
            "highlight-only" => Some(reconfigure(one_dark_highlighting())),
            "closed" => close_lint_panel(&state),
            _ => panic!("unexpected case: {name}"),
        };
        if let Some(transaction) = transaction {
            state.update(transaction).unwrap();
        }

        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(dark_appearance_enabled(&state), row["dark"], "{name}");
        let panel = LintState::get(&state).filter(|lint| lint.panel_open());
        assert_eq!(panel.is_some(), row["panel"], "{name}");
        let selected = panel.as_ref().and_then(|lint| lint.selected());
        assert_eq!(
            selected.map(|item| item.diagnostic.message.as_str()),
            row["row"].as_str(),
            "{name}"
        );
        let selection = state.selection().main();
        assert_eq!(
            json!([selection.anchor(), selection.head()]),
            row["selection"],
            "{name}"
        );

        let mark = lint_panel_active_mark(&state).map(|mark| {
            assert_eq!(mark.value.class(), "cm-lintRange cm-lintRange-active");
            (mark.from, mark.to, lint_active_range_background(&state))
        });
        let actual: Vec<_> = mark.into_iter().collect();
        let expected: Vec<_> = row["marks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                let rgba = u32::from_str_radix(item[2].as_str().unwrap(), 16).unwrap();
                (offset(&item[0]), offset(&item[1]), Color::from_rgba32(rgba))
            })
            .collect();
        assert_eq!(actual, expected, "{name}: active lint range and fill");
    }
}
