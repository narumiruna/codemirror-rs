use codemirror_rs::{
    autocomplete::{AutocompleteCommand, utf16::CompletionInteraction},
    commands::bindings::CommandId,
    lint::LintCommand,
    search::SearchAction,
    setup::SetupCommand,
    utf16::{
        EditorSelection, EditorState, Extension, TextInput,
        setup::{EditorView, basic_setup, minimal_setup},
        view::keymap::{KeyBinding, keymap_inputs},
    },
};
use serde_json::{Value, json};

fn name(id: SetupCommand) -> &'static str {
    use SetupCommand::*;
    match id {
        Editor(cmd) => cmd.upstream_name(),
        Completion(cmd) => match cmd {
            AutocompleteCommand::StartCompletion => "startCompletion",
            AutocompleteCommand::CloseCompletion => "closeCompletion",
            AutocompleteCommand::NextCompletion => "next",
            AutocompleteCommand::PreviousCompletion => "previous",
            AutocompleteCommand::NextCompletionPage => "nextPage",
            AutocompleteCommand::PreviousCompletionPage => "previousPage",
            AutocompleteCommand::AcceptCompletion => "acceptCompletion",
            AutocompleteCommand::DeleteBracketPair => "deleteBracketPair",
            _ => panic!("not a preset binding: {cmd:?}"),
        },
        Search(action) => match action {
            SearchAction::OpenSearchPanel => "openSearchPanel",
            SearchAction::CloseSearchPanel => "closeSearchPanel",
            SearchAction::FindNext => "findNext",
            SearchAction::FindPrevious => "findPrevious",
            SearchAction::GotoLine => "gotoLine",
            SearchAction::SelectSelectionMatches => "selectSelectionMatches",
            SearchAction::SelectNextOccurrence => "selectNextOccurrence",
            _ => panic!("not a preset binding: {action:?}"),
        },
        Fold => "foldCode",
        Unfold => "unfoldCode",
        FoldAll => "foldAll",
        UnfoldAll => "unfoldAll",
        Lint(LintCommand::OpenPanel) => "openLintPanel",
        Lint(LintCommand::NextDiagnostic) => "nextDiagnostic",
        _ => panic!("not a preset binding: {id:?}"),
    }
}

fn rows<C: Copy>(keys: &[KeyBinding<C>], cmd: impl Fn(C) -> SetupCommand) -> Value {
    let name = |id| name(cmd(id));
    json!(
        keys.iter()
            .map(|k| json!([
                k.key,
                k.mac,
                k.windows,
                k.linux,
                k.scope,
                k.run.map(&name),
                k.shift.map(&name),
                k.any.map(&name),
                k.prevent_default,
                k.stop_propagation
            ]))
            .collect::<Vec<_>>()
    )
}

#[test]
fn presets_install_the_pinned_groups_in_order_without_duplicates() {
    let pin: Value = serde_json::from_str(include_str!("fixtures/setup_package.json")).unwrap();
    for row in pin["cases"].as_array().unwrap() {
        let order = row[0].as_str().unwrap();
        let ext = Extension::group(order.chars().map(|c| {
            match c {
                'm' => minimal_setup(),
                'b' => basic_setup(),
                'B' => Extension::group([
                    basic_setup(),
                    CompletionInteraction {
                        default_keymap: Some(false),
                        ..Default::default()
                    }
                    .extension(),
                ]),
                _ => unreachable!(),
            }
        }));
        let state = EditorState::new_with_extensions(
            TextInput::Units(&[]),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        let view: codemirror_rs::utf16::view::EditorView = EditorView::new(state);
        assert_eq!(
            view.state().config().allow_multiple_selections(),
            row[2].as_bool().unwrap()
        );
        let mut names = vec![];
        for group in keymap_inputs(view.state()).unwrap().iter() {
            let (catalog, actual) =
                if let Some(keys) = group.downcast_ref::<Vec<KeyBinding<SetupCommand>>>() {
                    ("basic", rows(keys, |id| id))
                } else if let Some(keys) = group.downcast_ref::<Vec<KeyBinding<CommandId>>>() {
                    ("minimal", rows(keys, SetupCommand::Editor))
                } else {
                    (
                        "completion",
                        rows(
                            group
                                .downcast_ref::<Vec<KeyBinding<AutocompleteCommand>>>()
                                .unwrap(),
                            SetupCommand::Completion,
                        ),
                    )
                };
            assert_eq!(actual, pin["catalogs"][catalog], "{order}: {catalog}");
            names.push(catalog);
        }
        assert_eq!(json!(names), row[1], "{order}");
    }
}
