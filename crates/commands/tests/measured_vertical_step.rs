use codemirror_commands::utf16::{MeasuredVerticalLayout, measured_vertical_step};
use codemirror_state::{
    Assoc,
    utf16::{EditorSelection, EditorState, Text},
};
use codemirror_view::view::ScrollRect;

// Simulate unmounting the text, not a shaped row. No valid geometry or hit
// is available. A document edge alone must not trigger a measurement.
struct Unmounted {
    queries: usize,
}
impl MeasuredVerticalLayout for Unmounted {
    fn frame(&self) -> (ScrollRect, f64) {
        (
            ScrollRect {
                left: 0.,
                right: 0.,
                top: 0.,
                bottom: 0.,
            },
            0.,
        )
    }
    fn caret(&mut self, _: usize, _: Assoc) -> Option<ScrollRect> {
        self.queries += 1;
        None
    }
    fn hit(&mut self, _: f64, _: f64, _: Assoc) -> Option<(usize, Assoc)> {
        panic!("cannot hit-test unmounted text")
    }
}

#[test]
fn reject_unmeasured_positions_instead_of_estimating_a_column() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    let state = EditorState::new(doc, EditorSelection::single(1, 1)).unwrap();
    let start = |p| EditorSelection::cursor(p, Some(Assoc::Before), Some(1), Some(17.5));
    let mut host = Unmounted { queries: 0 };
    for (pos, dir) in [(0, Assoc::Before), (2, Assoc::After)] {
        assert_eq!(
            measured_vertical_step(&state, start(pos), dir, None, &mut host),
            Some(EditorSelection::cursor(
                pos,
                Some(Assoc::Before),
                None,
                None
            ))
        );
    }
    assert!(measured_vertical_step(&state, start(3), Assoc::Before, None, &mut host).is_none());
    assert!(
        measured_vertical_step(&state, start(1), Assoc::After, Some(f64::NAN), &mut host).is_none()
    );
    assert_eq!(host.queries, 0);
    assert!(measured_vertical_step(&state, start(1), Assoc::After, None, &mut host).is_none());
    assert_eq!(host.queries, 1);
}
