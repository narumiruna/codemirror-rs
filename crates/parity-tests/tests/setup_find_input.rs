use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    EditorSelection, EditorState, Extension, Text, Transaction,
    search::{
        self, SearchOptions, SearchPanelInput, SearchQuery, open_search_panel, search_panel_open,
        set_search_query,
    },
    setup::{
        SetupEditor, SetupHostAction, SetupKeyContext, SetupKeyResult, basic_setup, minimal_setup,
    },
    view::{
        SCROLL_INTO_VIEW, ScrollStrategy, ScrollTarget,
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        update_listener,
    },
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

// Test the public UTF-8 host boundary. The host applies the focus request,
// draws the returned marks, and delivers the announcement to accessibility.
#[test]
fn f3_routes_match_browser_selections_and_announcements_without_requesting_focus() {
    for row in include_str!("fixtures/setup_find_keys_browser.jsonl").lines() {
        let row: serde_json::Value = serde_json::from_str(row).unwrap();
        let source = row["source"].as_str().unwrap();
        let text = Text::new(source);
        let messages = Arc::new(Mutex::new(Vec::new()));
        let sink = messages.clone();
        let mut state = EditorState::create_from_text(
            text.clone(),
            None,
            Extension::group([
                search::extension(Default::default()),
                search::scroll_to_match(|range, request| {
                    SCROLL_INTO_VIEW.of(ScrollTarget {
                        y: if request.view().unwrap().focused() {
                            ScrollStrategy::Center
                        } else {
                            ScrollStrategy::End
                        },
                        ..ScrollTarget::new(range)
                    })
                }),
                update_listener(move |update| {
                    sink.lock()
                        .unwrap()
                        .extend(update.announcements().map(str::to_owned));
                    Ok(())
                }),
            ]),
        )
        .unwrap();
        state
            .update(open_search_panel(&state, SearchPanelInput::Missing).unwrap())
            .unwrap();
        let mut setup = if row["preset"] == "basic" {
            basic_setup(state, KeyPlatform::Linux).unwrap()
        } else {
            minimal_setup(state, KeyPlatform::Linux)
        };
        query(&mut setup, "hit");
        let panel = row["scope"] == "panel";
        setup.view_mut().set_focus(!panel, ()).unwrap();
        let input = if panel {
            SearchPanelInput::Focused
        } else {
            SearchPanelInput::Unfocused
        };
        for step in row["steps"].as_array().unwrap() {
            let result = press(&mut setup, "F3", false, step["key"] == "shift-f3", input);
            assert_eq!(result.key.handled, step["handled"]);
            let scroll = setup.view_mut().take_scroll_target();
            assert_eq!(
                scroll.map(|r| r.y),
                result.key.handled.then_some(if panel {
                    ScrollStrategy::End
                } else {
                    ScrollStrategy::Center
                })
            );
            assert_eq!(
                result.host_action,
                (panel && result.key.handled).then_some(SetupHostAction::SelectSearchInput)
            );
            let [from, to] = serde_json::from_value(step["selection"].clone()).unwrap();
            assert_eq!(setup.view().state().selection().main().range(), from..to);
            assert_eq!(
                serde_json::json!(std::mem::take(&mut *messages.lock().unwrap())),
                step["announcements"]
            );
            let marks = setup.decorations().unwrap().search_matches;
            let actual: Vec<_> = marks
                .iter(0)
                .map(|mark| (mark.from, mark.to, mark.value.class()))
                .collect();
            let expected: Vec<_> = source
                .match_indices("hit")
                .map(|(at, word)| {
                    (
                        at,
                        at + word.len(),
                        if at == from && at + word.len() == to {
                            "cm-searchMatch cm-searchMatch-selected"
                        } else {
                            "cm-searchMatch"
                        },
                    )
                })
                .collect();
            assert_eq!(actual, expected);
        }
        assert!(setup.view().state().text().same_node(&text));
        assert_eq!(setup.view().undo_depth(), 0);
    }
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
