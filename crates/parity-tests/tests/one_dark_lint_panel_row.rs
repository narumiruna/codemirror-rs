//! Compare native Diagnostics list row paint with the pinned browser's stock selectors.

use codemirror_rs::{
    Compartment, EditorState, Extension, Transaction,
    lint::{
        Action, Diagnostic, LintConfig, LintPanelRowContent, Severity, close_lint_panel,
        lint_panel_action_keys, lint_panel_presentation, linter, open_lint_panel,
        plan_lint_panel_row_selection, set_diagnostics_for,
    },
    theme_one_dark::{
        Color, SurfaceStyle, ViewColorProperty, ViewColorRole, dark_appearance,
        dark_appearance_enabled, lint_panel_row_style, one_dark, one_dark_highlighting,
        one_dark_theme, override_view_color, panel_style,
    },
    view::{EditorView, panels::PanelPlacement},
};
use serde_json::{Value, json};

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn color(value: &Value) -> Color {
    Color::from_rgba32(u32::from_str_radix(value.as_str().unwrap(), 16).unwrap())
}

fn surface(value: &Value) -> SurfaceStyle {
    SurfaceStyle {
        foreground: color(&value["foreground"]),
        background: color(&value["background"]),
    }
}

fn update(view: &mut EditorView<()>, transaction: Transaction) {
    view.update(transaction, (), |_| (None, ())).unwrap();
}

#[test]
fn stock_diagnostics_rows_follow_selection_list_focus_and_appearance() {
    let mut rows = include_str!("fixtures/one_dark_lint_panel_row_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    let doc = setup["doc"].as_str().unwrap();
    let system_selection = surface(&setup["systemSelection"]);
    let diagnostics = setup["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let mut diagnostic = Diagnostic::new(
                offset(&item[0])..offset(&item[1]),
                Severity::Warning,
                item[2].as_str().unwrap(),
            );
            diagnostic
                .actions
                .push(Action::new("Fix", |_, _| panic!("unexpected action")));
            diagnostic
        })
        .collect();
    let slot = Compartment::new();
    let state = EditorState::with_extensions(
        doc,
        Extension::group([
            linter(None, LintConfig::default()),
            slot.of(Extension::default()),
        ]),
    )
    .unwrap();
    let set = set_diagnostics_for(&state, diagnostics);
    let mut view = EditorView::new(state);
    update(&mut view, set);
    let open = open_lint_panel(view.state()).unwrap();
    update(&mut view, open);

    for row in rows {
        let name = row["name"].as_str().unwrap();
        let extension = match name {
            "light-list" | "light-editor" | "removed" => Extension::default(),
            "dark-list" | "dark-action" => dark_appearance(),
            "theme-action" | "theme-list" => one_dark_theme(),
            "theme-override" => Extension::group([
                override_view_color(
                    ViewColorRole::BottomPanel,
                    ViewColorProperty::Foreground,
                    Color::from_rgba32(0x1357_9bff),
                ),
                one_dark_theme(),
            ]),
            "combined-editor" | "combined-list" => one_dark(),
            "highlight-only" => one_dark_highlighting(),
            _ => panic!("unexpected step: {name}"),
        };
        let previous = view.state().selection().clone();
        update(
            &mut view,
            Transaction::default().with_effects([slot.reconfigure(extension)]),
        );
        assert_eq!(view.state().selection(), &previous, "{name}");
        if name == "theme-override" {
            let panels = lint_panel_presentation(&view).unwrap();
            let transaction = plan_lint_panel_row_selection(&view, panels.rows[1].id).unwrap();
            update(&mut view, transaction);
        }
        let focus = row["focus"].as_str().unwrap();
        view.set_focus(focus == "editor", ()).unwrap();
        let state = view.state();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(dark_appearance_enabled(state), row["dark"], "{name}");
        let selection = state.selection().main();
        assert_eq!(
            json!([selection.anchor(), selection.head()]),
            row["selection"],
            "{name}"
        );
        let panel = panel_style(state, PanelPlacement::Bottom);
        let expected_panel = surface(&row["panel"]);
        assert_eq!(panel.foreground, expected_panel.foreground, "{name}");
        assert_eq!(panel.background, expected_panel.background, "{name}");
        let list = lint_panel_presentation(&view).unwrap();
        let options = row["options"].as_array().unwrap();
        assert_eq!(list.rows.len(), options.len(), "{name}");
        for (option, expected) in list.rows.iter().zip(options) {
            let LintPanelRowContent::Diagnostic(diagnostic) = &option.content else {
                panic!("expected diagnostic: {name}");
            };
            assert_eq!(diagnostic.message, expected["message"], "{name}");
            let selected = list.active_descendant == Some(option.id);
            assert_eq!(selected, expected["selected"], "{name}");
            if selected {
                assert_eq!(diagnostic.message, row["selected"], "{name}");
            }
            let paint = lint_panel_row_style(
                state,
                panel.foreground,
                selected,
                (focus == "list").then_some(system_selection),
            );
            assert_eq!(
                paint.surface,
                surface(expected),
                "{name}: {}",
                diagnostic.message
            );
            assert_eq!(paint.underline_action_key, expected["underline"], "{name}");
            let access_key = lint_panel_action_keys(diagnostic).next().unwrap().unwrap();
            assert_eq!(access_key.to_string(), expected["accessKey"], "{name}");
        }
    }
    let close = close_lint_panel(view.state()).unwrap();
    update(&mut view, close);
    assert!(lint_panel_presentation(&view).is_none());
}
