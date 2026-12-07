use codemirror_search::{self as search, RegExpExec, SearchConfig, SearchOptions, utf16 as units};
use codemirror_state::{
    Compartment, ConfigurationError, EditorState, Extension, Text, Transaction,
};

#[test]
fn partial_byte_defaults_merge_and_conflicts_do_not_replace_a_live_query() {
    let config = search::extension_with_config;
    let a = SearchConfig {
        literal: Some(true),
        ..Default::default()
    };
    let b = SearchConfig {
        regexp: Some(true),
        ..Default::default()
    };
    let slot = Compartment::new();
    let mut state =
        EditorState::with_extensions("x", Extension::group([config(a), slot.of(config(b))]))
            .unwrap();
    let expected = SearchOptions {
        literal: true,
        regexp: true,
        ..Default::default()
    };
    assert_eq!(search::get_search_query(&state).options(), expected);
    let conflicting = config(SearchConfig {
        literal: Some(false),
        ..b
    });
    assert!(
        state
            .update(Transaction::default().with_effects([slot.reconfigure(conflicting)]))
            .is_err()
    );
    assert_eq!(search::get_search_query(&state).options(), expected);
    let options = SearchOptions::default();
    for other in [
        SearchOptions {
            case_sensitive: true,
            ..options
        },
        SearchOptions {
            whole_word: true,
            ..options
        },
        SearchOptions {
            regexp: true,
            ..options
        },
        SearchOptions {
            literal: true,
            ..options
        },
    ] {
        assert_eq!(
            EditorState::with_extensions(
                "",
                Extension::group([search::extension(options), search::extension(other)])
            )
            .unwrap_err(),
            ConfigurationError::InvalidFieldData
        );
    }
}

#[test]
fn an_open_snapshot_constructs_a_new_panel_bound_to_each_host() {
    use codemirror_view::view::{EditorView, ViewHost};
    use std::sync::Arc;
    struct Panel(ViewHost, bool);
    impl search::SearchPanel for Panel {}
    let factory = search::search_panel_view_factory(|cx| Panel(cx.host.clone(), cx.focused));
    let mut state = EditorState::with_extensions("x", factory).unwrap();
    state
        .update(search::open_search_panel(&state, search::SearchPanelInput::Missing).unwrap())
        .unwrap();
    let owners = [Arc::new(1u8), Arc::new(2u8)];
    let [mut first, second] = owners
        .each_ref()
        .map(|owner| EditorView::<()>::new_with_host(state.clone(), ViewHost::bind(owner)));
    first.set_focus(true, ()).unwrap();
    first.set_state(state.clone());
    let a = search::get_search_panel::<Panel, _>(&first).unwrap();
    let b = search::get_search_panel::<Panel, _>(&second).unwrap();
    assert!(a.1 && !b.1);
    assert!(Arc::ptr_eq(&a.0.get::<u8>().unwrap(), &owners[0]));
    assert!(Arc::ptr_eq(&b.0.get::<u8>().unwrap(), &owners[1]));
    drop(owners);
    assert!(a.0.get::<u8>().is_none() && b.0.get::<u8>().is_none());
}

#[test]
fn mix_overlapping_and_disjoint_steps_on_the_same_lossless_cursor() {
    let high = 0xd800;
    let doc = codemirror_state::utf16::Text::from_units(&[high; 6]).unwrap();
    for mut cursor in [
        units::SearchCursor::new(&doc, &[0xd800; 2]),
        units::SearchCursor::new_normalized(&doc, &[high; 2], false),
    ] {
        assert_eq!(cursor.next().unwrap().range, 0..2);
        assert_eq!(cursor.next_overlapping().unwrap().range, 1..3);
        assert_eq!(cursor.next().unwrap().range, 3..5);
        assert_eq!(cursor.next_overlapping().unwrap().range, 4..6);
        assert!(cursor.next_overlapping().is_none());
        assert!(cursor.next().is_none());
    }
}

#[test]
fn literal_test_gets_the_completing_fragment_not_the_matched_slice() {
    let text = codemirror_state::utf16::Text::from_lines(&[&[88, 0xd800], &[97, 98, 99]]).unwrap();
    let cursor =
        units::SearchCursor::in_range_normalized(&text, &[0xd800, 10, 97], 1..5, false).unwrap();
    assert_eq!(
        cursor
            .with_candidate_test(|range, buffer, origin| {
                assert_eq!((range, buffer, origin), (1..4, &[97, 98][..], 3));
                true
            })
            .next()
            .unwrap()
            .range,
        1..4
    );
    let mut line_break =
        units::SearchCursor::new(&text, &[10]).with_candidate_test(|_, b, start| {
            assert_eq!((b, start), (&[10][..], 2));
            true
        });
    assert_eq!(line_break.next().unwrap().range, 2..3);
    // Two normalized f's in one ligature: rejecting the first must not skip the second.
    let text = codemirror_state::utf16::Text::from_units(&[0xfb00]).unwrap();
    let mut calls = 0;
    let mut c =
        units::SearchCursor::new_normalized(&text, &[102], false).with_candidate_test(|_, _, _| {
            calls += 1;
            calls == 2
        });
    assert!(!c.next().unwrap().precise);
    assert!(c.next_overlapping().is_none());
}

#[test]
fn direct_exec_tests_keep_window_indices_and_decoded_capture_keys_across_all_tiers() {
    let bytes = Text::new("x\n🦀zoo");
    let raw =
        codemirror_state::utf16::Text::from_lines(&[&[120], &[0xd83e, 0xdd80, 122, 111, 111]])
            .unwrap();
    for pattern in [
        r"(?<w\u006frd>oo)(?<absent>x)?",
        r"(?<word>o+)(?<absent>x)?",
        r"(?<word>o+)\k<word>(?<absent>x)?",
    ] {
        let check = |m: RegExpExec<'_>| {
            assert_eq!(m.index, 3);
            assert_eq!(m.input, [0xd83e, 0xdd80, 122, 111, 111]);
            assert_eq!(m.captures[0], Some(&[111, 111][..]));
            let groups = m.groups.unwrap();
            assert!(groups.iter().map(|(name, _)| name).eq(["word", "absent"]));
            assert_eq!(groups["word"], m.captures[1]);
            assert_eq!(groups["absent"], None);
            true
        };
        let mut b = search::RegExpCursor::new(&bytes, pattern)
            .unwrap()
            .with_exec_test(|range, m| {
                assert_eq!(range, 7..9);
                check(m)
            });
        let mut u = units::RegExpCursor::new(&raw, &pattern.encode_utf16().collect::<Vec<_>>())
            .unwrap()
            .with_exec_test(|range, m| {
                assert_eq!(range, 5..7);
                check(m)
            });
        assert_eq!(b.try_next().unwrap().unwrap().range, 7..9);
        assert_eq!(u.try_next().unwrap().unwrap().range, 5..7);
    }
    // Only the participating slot supplies the shared key.
    let raw = codemirror_state::utf16::Text::from_units(&[98, 98]).unwrap();
    let pattern: Vec<_> = "(?<x>a)|(?<x>b+)".encode_utf16().collect();
    let hit = units::RegExpCursor::new(&raw, &pattern)
        .unwrap()
        .with_exec_test(|_, m| {
            assert_eq!(m.groups.unwrap()["x"], Some(&[98, 98][..]));
            true
        })
        .next()
        .unwrap();
    assert_eq!(hit.range, 0..2);
}
