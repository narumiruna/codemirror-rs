use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorSelection, EditorState, Text, TransactionSpec},
};
use codemirror_view::view::utf16::{
    EditorView, Viewport,
    display::{
        blocks::BlockInfo,
        geometry::{CellKind, MeasuredContent, VisualCell, VisualRow},
    },
    selection_layers::SelectionGeometry,
};

fn state() -> EditorState {
    EditorState::new(
        Text::from_units(&[0xd83e, 0xdd80, 0xd800, 65]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap()
}
fn cell(start: usize, end: usize, left: f64, right: f64, rtl: bool) -> VisualCell {
    VisualCell {
        range: start..end,
        x: left..right,
        rtl,
        kind: CellKind::Text,
    }
}
fn layout(s: &EditorState) -> MeasuredContent {
    MeasuredContent::new(
        s,
        vec![
            VisualRow {
                start: 0,
                y: 0.0..10.0,
                content_y: 0.0..10.0,
                cells: vec![cell(0, 2, 0., 10., false), cell(2, 3, 10., 17., true)],
            },
            VisualRow {
                start: 3,
                y: 10.0..20.0,
                content_y: 10.0..20.0,
                cells: vec![cell(3, 4, 0., 8., false)],
            },
        ],
        vec![(
            BlockInfo {
                range: 0..4,
                y: 0.0..20.0,
                widget: None,
            },
            false,
        )],
    )
    .unwrap()
}

#[test]
fn snapshot_affinity_and_origin_are_not_interchangeable() {
    let s = state();
    let frame = layout(&s);
    let mut v = EditorView::new(s);
    v.place_content(&frame, [5., -2.]).unwrap();
    assert_eq!(v.coords_for_char(1), v.coords_for_char(0));
    assert_eq!(v.coords_at_pos(2, Assoc::Before).unwrap().left, 15.);
    assert_eq!(v.coords_at_pos(2, Assoc::After).unwrap().left, 22.);
    assert_eq!(v.coords_at_pos(3, Assoc::Before).unwrap().top, -2.);
    assert_eq!(v.coords_at_pos(3, Assoc::After).unwrap().top, 8.);
    assert_eq!(v.pos_at_coords(16., 0.), Some(3));
    assert_eq!(
        v.pos_and_side_at_coords(16., 0.).unwrap().assoc(),
        Some(Assoc::Before)
    );
    assert!(v.pos_at_coords(0., -3.).is_none());
    assert!(v.pos_at_coords(f64::NAN, 8.).is_none());
    assert_eq!((&v).selection_rects(0..3).len(), 1);
    assert!(v.place_content(&frame, [f64::NAN, 1.]).is_err());
    assert_eq!(v.document_top(), Some(-2.));
    v.dispatch(&[TransactionSpec {
        selection: Some(&EditorSelection::single(4, 4)),
        ..Default::default()
    }])
    .unwrap();
    assert!(v.coords_at_pos(2, Assoc::After).is_none());
    assert_eq!(
        v.place_content(&frame, [0.; 2]),
        Err(EditError::MismatchedSnapshot)
    );
    let next = layout(v.state());
    v.place_content(&next, [0.; 2]).unwrap();
    v.set_viewport(Viewport::new(v.state().text(), 3..4, std::iter::once(3..4)).unwrap())
        .unwrap();
    assert!(v.content_height().is_none());
    v.place_content(&next, [0.; 2]).unwrap();
    v.set_state(state());
    assert!(v.line_block_at(0).is_none());
}

#[test]
fn reject_reversed_cells_and_incomplete_blocks() {
    let s = state();
    let frame = layout(&s);
    let mut rows = frame.rows().to_vec();
    let b = frame.lines()[0].parts[0].clone();
    rows[0].cells.swap(0, 1);
    assert!(MeasuredContent::new(&s, rows, vec![(b.clone(), false)]).is_err());
    assert!(
        MeasuredContent::new(
            &s,
            frame.rows().to_vec(),
            vec![(BlockInfo { range: 0..3, ..b }, false)]
        )
        .is_err()
    );
}
