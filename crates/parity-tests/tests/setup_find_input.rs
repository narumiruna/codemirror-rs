use std::time::Duration;

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Text, Transaction,
    search::{SearchOptions, SearchPanelInput, SearchQuery, search_panel_open, set_search_query},
    setup::{SetupEditor, SetupHostAction, SetupKeyContext, SetupKeyResult, basic_setup},
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform},
};

fn press(
    setup: &mut SetupEditor<()>,
    name: &str,
    control: bool,
    shift: bool,
    input: SearchPanelInput,
) -> SetupKeyResult<()> {
    let scope = if input == SearchPanelInput::Focused {
        "search-panel"
    } else {
        "editor"
    };
    setup
        .key_event_with(
            KeyEvent::new(
                name,
                KeyModifiers {
                    control,
                    shift,
                    ..Default::default()
                },
            ),
            Duration::ZERO,
            (),
            SetupKeyContext {
                scope,
                search_panel_input: input,
                ..Default::default()
            },
        )
        .unwrap()
}

fn setup() -> SetupEditor<()> {
    let state = EditorState::create_from_text(
        Text::new("aéb céd"),
        Some(EditorSelection::single(1, 3)),
        Extension::default(),
    )
    .unwrap();
    let mut setup = basic_setup(state, KeyPlatform::Linux).unwrap();
    let open = press(&mut setup, "f", true, false, SearchPanelInput::Missing);
    assert_eq!(open.host_action, Some(SetupHostAction::FocusSearchPanel));
    setup
}

fn query(setup: &mut SetupEditor<()>, text: &str) {
    setup
        .view_mut()
        .update(
            Transaction::default().with_effects([set_search_query(SearchQuery::from_input(
                text,
                SearchOptions::default(),
            ))]),
            (),
            |_| (None, ()),
        )
        .unwrap();
}

#[test]
fn find_navigation_reselects_the_query_when_the_main_field_has_focus() {
    let mut setup = setup();
    let focused = SearchPanelInput::Focused;
    let next = press(&mut setup, "g", true, false, focused);
    assert!(next.key.handled);
    assert_eq!(
        setup.view().state().selection(),
        &EditorSelection::single(6, 8)
    );
    assert_eq!(next.host_action, Some(SetupHostAction::SelectSearchInput));
    query(&mut setup, "b");
    let enter = press(&mut setup, "Enter", false, false, focused);
    assert!(enter.key.handled);
    assert_eq!(
        setup.view().state().selection(),
        &EditorSelection::single(3, 4)
    );
    assert_eq!(enter.host_action, Some(SetupHostAction::SelectSearchInput));
    query(&mut setup, "é");
    let previous = press(&mut setup, "Enter", false, true, focused);
    assert!(previous.key.handled);
    assert_eq!(
        setup.view().state().selection(),
        &EditorSelection::single(1, 3)
    );
    assert_eq!(
        previous.host_action,
        Some(SetupHostAction::SelectSearchInput)
    );
    assert_eq!(setup.view().state().text().as_str(), "aéb céd");
    assert_eq!(setup.view().undo_depth(), 0);
}

#[test]
fn missing_match_or_unfocused_field_does_not_select_input() {
    let mut setup = setup();
    let next = press(&mut setup, "g", true, false, SearchPanelInput::Unfocused);
    assert!(next.key.handled);
    assert_eq!(next.host_action, None);
    query(&mut setup, "absent");
    let enter = press(&mut setup, "Enter", false, false, SearchPanelInput::Focused);
    assert!(enter.key.handled);
    assert_eq!(enter.host_action, None);
    assert!(search_panel_open(setup.view().state()));
    assert_eq!(
        setup.view().state().selection(),
        &EditorSelection::single(6, 8)
    );
}
