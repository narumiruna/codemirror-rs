use super::*;
use crate::NativeWidget;
use codemirror_state::utf16::{EditorSelection, TransactionSpec, UnitRange};
use codemirror_view::view::utf16::{EditorView, decorations::WidgetSpec};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Tall(Arc<AtomicUsize>);
impl NativeWidget for Tall {
    fn estimated_height(&self) -> Option<f32> {
        Some(12.)
    }
    fn measure(&self, width: f32) -> [f32; 2] {
        self.0.fetch_add(1, Ordering::Relaxed);
        [width, 61.]
    }
}

#[test]
fn gaps_have_block_heights_but_no_cells_or_widget_bodies() {
    let text = Text::from_units(&"x\n".repeat(480).encode_utf16().collect::<Vec<_>>()).unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let at = text.line(350).unwrap().range.start;
    let field = DecorationSet::new(
        &text,
        vec![UnitRange::new(
            at,
            at,
            Decoration::widget(
                Widget::new(Tall(count.clone())),
                WidgetSpec {
                    block: true,
                    side: -1,
                    ..Default::default()
                },
            ),
        )],
        false,
    )
    .unwrap();
    let sets = Arc::new(vec![field]);
    let mut view = EditorView::new(EditorState::new(text, EditorSelection::single(0, 0)).unwrap());
    let mut shaper = Shaper::new(TextStyle {
        family: "DejaVu Sans Mono".into(),
        size: 16.,
        line_height: 24.,
    });
    let first = shaper
        .build_window(view.state(), sets.clone(), 90., 0.0..104., &[])
        .unwrap();
    assert!(first.lines.len() < 50 && first.widgets.is_empty());
    assert_eq!(count.load(Ordering::Relaxed), 0);
    view.place_content(&first.content, [0.; 2]).unwrap();
    let group = view.line_block_at(at).unwrap();
    let top = group.y.start;
    assert_eq!(group.y.end - top, 36.);
    assert!(view.coords_for_char(at).is_none() && view.pos_at_coords(0., top + 2.).is_none());
    let middle = shaper
        .build_window(view.state(), sets.clone(), 90., top..top + 104., &[])
        .unwrap();
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert_eq!(middle.widgets.len(), 1);
    assert_eq!(middle.content.height() - first.content.height(), 49.);
    view.place_content(&middle.content, [0., -top]).unwrap();
    assert_eq!(view.pos_at_coords(3., 33.), Some(at));
    view.dispatch(&[TransactionSpec {
        selection: Some(&EditorSelection::single(1, 1)),
        ..Default::default()
    }])
    .unwrap();
    let away = shaper
        .build_window(view.state(), sets, 90., 0.0..104., &[])
        .unwrap();
    assert!(away.widgets.is_empty());
    assert_eq!(away.content.height(), middle.content.height());
    assert_eq!(count.load(Ordering::Relaxed), 1);
}
