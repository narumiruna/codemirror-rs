use std::time::{Duration, Instant};

use codemirror_lint::LintGutterHover;
use codemirror_view::view::tooltips::{TooltipPoint, TooltipRect};

#[test]
fn early_cancelled_and_restarted_wakes_do_not_open_the_marker() {
    let rect = TooltipRect {
        left: 20.,
        top: 16.,
        right: 32.,
        bottom: 28.,
    };
    let mut hover = LintGutterHover::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let p = TooltipPoint { x: 24., y: 20. };
    hover.enter(start, Duration::from_millis(120));
    assert!(!hover.pointer_move(at(105), p, rect, true, false));
    assert!(!hover.poll(at(120)));
    assert_eq!(hover.deadline(), Some(at(225)));
    // Leaving the marker cancels a pending dwell even within the margin.
    assert!(!hover.pointer_move(at(220), TooltipPoint { x: 33., ..p }, rect, false, false));
    assert!(!hover.poll(at(300)));
    hover.enter(at(300), Duration::from_millis(30));
    assert!(!hover.poll(at(329)));
    assert!(hover.poll(at(330)));
    assert!(!hover.poll(at(330)));
    for (x, y, over_child) in [
        (10.1, 20., false),
        (41.9, 20., false),
        (24., 6.1, false),
        (24., 37.9, false),
        (99., 99., true),
    ] {
        assert!(!hover.pointer_move(at(340), TooltipPoint { x, y }, rect, false, over_child));
    }
    // Exactly ten pixels from any edge is outside the pin's strict bounds.
    for (x, y) in [(10., 20.), (42., 20.), (24., 6.), (24., 38.)] {
        hover.enter(at(350), Duration::ZERO);
        assert!(hover.poll(at(350)));
        assert!(hover.pointer_move(at(351), TooltipPoint { x, y }, rect, false, false));
        assert!(!hover.pointer_move(at(352), TooltipPoint { x, y }, rect, false, false));
    }
}
