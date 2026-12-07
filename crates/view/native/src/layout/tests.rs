use super::*;
use crate::NativeWidget;
use codemirror_state::utf16::{EditorSelection, Text, UnitRange};
use codemirror_view::view::utf16::{EditorView, decorations::ReplaceSpec};
use gpui::{Bounds, Pixels, Window};
struct Chip(f32);
impl NativeWidget for Chip {
    fn measure(&self, _: f32) -> [f32; 2] {
        [self.0, 10.]
    }
    fn paint(&self, _: Bounds<Pixels>, _: &mut Window) {
        unreachable!("shaping never paints")
    }
}
#[test]
fn empty_row_and_widget_inside_surrogate_pair_keep_source_offsets() {
    use codemirror_view::view::utf16::decorations::WidgetSpec;
    let state = EditorState::new(
        Text::from_units(&[]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    let mut v = EditorView::new(state);
    let mut shaper = Shaper::new(TextStyle {
        family: "DejaVu Sans Mono".into(),
        size: 16.,
        line_height: 24.,
    });
    let empty = shaper.build(v.state(), &[], 80.).unwrap();
    v.place_content(&empty.content, [0.; 2]).unwrap();
    assert_eq!(v.pos_at_coords(70., 12.), Some(0));
    assert!(v.coords_at_pos(0, Assoc::After).is_some());
    assert!(v.coords_for_char(0).is_none());
    v.apply_input(0..0, &Text::from_units(&[0xd83e, 0xdd80]).unwrap(), None)
        .unwrap();
    let set = DecorationSet::new(
        v.state().text(),
        vec![UnitRange::new(
            1,
            1,
            Decoration::widget(
                Widget::new(Chip(20.)),
                WidgetSpec {
                    side: 1,
                    ..Default::default()
                },
            ),
        )],
        false,
    )
    .unwrap();
    let f = shaper.build(v.state(), &[set], 80.).unwrap();
    v.place_content(&f.content, [0.; 2]).unwrap();
    let before = v.coords_for_char(0).unwrap();
    let after = v.coords_for_char(1).unwrap();
    assert_eq!(after.left - before.right, 20.);
    let box_edge = v.coords_at_pos(1, Assoc::After).unwrap();
    assert_eq!(box_edge.left, before.right);
    assert_eq!(box_edge.bottom - box_edge.top, 10.);
    assert_eq!(v.pos_at_coords(before.right + 10., 12.), Some(1));
    assert_eq!(v.state().text().to_units(), [0xd83e, 0xdd80]);
}

#[test]
fn reuse_surviving_paragraph_shapes_but_rebind_positions_and_remeasure_widgets() {
    let state = EditorState::new(
        Text::from_units(&[65, 10, 0xd800, 66, 67, 68]).unwrap(),
        EditorSelection::single(0, 0),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let mut shaper = Shaper::new(TextStyle {
        family: "DejaVu Sans Mono".into(),
        size: 16.,
        line_height: 24.,
    });
    let chip = |state: &EditorState, at, w| {
        DecorationSet::new(
            state.text(),
            vec![UnitRange::new(
                at,
                at + 2,
                Decoration::replace(Some(Widget::new(Chip(w))), ReplaceSpec::default()),
            )],
            false,
        )
        .unwrap()
    };
    let a = shaper
        .build(view.state(), &[chip(view.state(), 3, 12.)], 100.)
        .unwrap();
    let visible_a = visible(&a, view.state().text(), 0.0..100.).unwrap();
    assert_eq!(visible_a.visible_ranges(), &[0..3, 5..6]);
    view.apply_input(0..1, &Text::from_units(&[88, 89]).unwrap(), None)
        .unwrap();
    let b = shaper
        .build(view.state(), &[chip(view.state(), 4, 12.)], 100.)
        .unwrap();
    assert!(!Rc::ptr_eq(&a.lines[0].1, &b.lines[0].1));
    assert!(Rc::ptr_eq(&a.lines[1].1, &b.lines[1].1));
    view.place_content(&b.content, [0.; 2]).unwrap();
    assert!(
        view.coords_for_char(3).is_some(),
        "the lone high surrogate still has its own cell"
    );
    assert!(view.coords_for_char(4).is_none());
    assert!(view.coords_for_char(6).is_some());
    let c = shaper
        .build(view.state(), &[chip(view.state(), 4, 36.)], 100.)
        .unwrap();
    assert!(Rc::ptr_eq(&b.lines[0].1, &c.lines[0].1));
    assert!(!Rc::ptr_eq(&b.lines[1].1, &c.lines[1].1));
    let d = shaper
        .build(view.state(), &[chip(view.state(), 4, 36.)], 50.)
        .unwrap();
    assert!(!Rc::ptr_eq(&c.lines[1].1, &d.lines[1].1));
}
