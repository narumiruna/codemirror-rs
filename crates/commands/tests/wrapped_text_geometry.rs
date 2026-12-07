use codemirror_commands::utf16::{
    LineBoundaryGeometry, wrapped_block_geometry, wrapped_text_geometry,
};
use codemirror_state::{
    Assoc,
    utf16::{EditorSelection, EditorState, Text},
};

#[test]
fn reject_invalid_display_blocks_before_querying_a_row() {
    let text = Text::from_lines(&[&[97], &[98]]).unwrap();
    let state = EditorState::new(text, EditorSelection::single(2, 2)).unwrap();
    for invalid in [None, Some(0..1), Some(0..4)] {
        let mut layout =
            wrapped_block_geometry(&state, |_| invalid.clone(), |_, _| panic!("invalid block"));
        assert!(
            layout
                .move_to_boundary(state.selection().main(), Assoc::Before, true)
                .is_none()
        );
    }
    let mut joined = wrapped_block_geometry(&state, |_| Some(0..3), |_, _| None);
    assert_eq!(
        joined
            .move_to_boundary(state.selection().main(), Assoc::Before, true)
            .unwrap()
            .head(),
        0
    );
}

#[test]
fn row_queries_use_units_and_do_not_cross_stored_line_edges() {
    let text = Text::from_lines(&[&[0xd800, 13], &[0xd83d, 0xde00, 0xdfff]]).unwrap();
    let state = EditorState::new(text, EditorSelection::single(3, 3)).unwrap();
    let mut probes = Vec::new();
    {
        let mut rows = wrapped_text_geometry(&state, |at, dir| {
            probes.push((at, dir));
            None // No measured row: use the stored block edge.
        });
        let before = |at| EditorSelection::cursor(at, Some(Assoc::Before), None, None);
        for (start, dir, wrap, edge) in [
            (3, Assoc::Before, true, 3), // Do not probe the preceding break.
            (5, Assoc::After, true, 6),  // Probe inside the surrogate pair.
            (6, Assoc::After, false, 6), // Full block: do not query the host.
        ] {
            assert_eq!(
                rows.move_to_boundary(before(start), dir, wrap),
                Some(EditorSelection::cursor(edge, Some(dir), None, None))
            );
        }
    }
    assert_eq!(probes, [(3, Assoc::Before), (4, Assoc::After)]);
    let mut stale = wrapped_text_geometry(&state, |_, _| Some((2, Assoc::Before)));
    assert!(
        stale
            .move_to_boundary(state.selection().main(), Assoc::After, true)
            .is_none()
    );
}
