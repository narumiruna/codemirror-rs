//! Scroll interception and covered edges for one native scroller.
//! Adapted from CodeMirror view 6.44.0. See `docs/licenses/codemirror-view.txt`.

use std::sync::{Arc, LazyLock};

use crate::{Assoc, EditorState, Extension, Facet};

use super::{
    FixedScroller, ScrollDelta, ScrollRect, ScrollTarget, ViewException, Viewport, log_exception,
};

/// State and document viewport for the layout in which a scroll will run.
/// The host supplies the viewport and current focus. Callbacks must not
/// initiate editor updates.
#[derive(Clone, Copy)]
pub struct ScrollView<'a> {
    pub state: &'a EditorState,
    pub viewport: &'a Viewport,
    pub focused: bool,
}

type Handler =
    Arc<dyn Fn(ScrollView<'_>, ScrollTarget) -> Result<bool, ViewException> + Send + Sync>;
static SCROLL_HANDLERS: LazyLock<Facet<Handler, Vec<Handler>>> = LazyLock::new(Facet::collect);

/// Register a handler for ordinary scroll reveals, in extension precedence
/// order. Return `true` to suppress the default reveal and later handlers.
pub fn scroll_handler(
    handler: impl Fn(ScrollView<'_>, ScrollTarget) -> bool + Send + Sync + 'static,
) -> Extension {
    try_scroll_handler(move |view, target| Ok(handler(view, target)))
}

/// Register a handler that can fail. Report errors to the view exception sink
/// and continue with the next handler. Rust panics are not intercepted.
pub fn try_scroll_handler(
    handler: impl Fn(ScrollView<'_>, ScrollTarget) -> Result<bool, ViewException>
    + Send
    + Sync
    + 'static,
) -> Extension {
    SCROLL_HANDLERS.of(Arc::new(handler))
}

/// Absolute physical edges of the visible area, in the same units and
/// coordinate space as the client bounds of this scroller. For example, a
/// left overlay supplies the coordinate of its right edge as `left`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CoveredMargins {
    pub left: Option<f64>,
    pub top: Option<f64>,
    pub right: Option<f64>,
    pub bottom: Option<f64>,
}

/// Insets from a known reference rectangle, in physical axes. These are
/// distinct from the per-target or automatic caret reveal margins.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollMargins {
    pub left: Option<f64>,
    pub top: Option<f64>,
    pub right: Option<f64>,
    pub bottom: Option<f64>,
}

impl CoveredMargins {
    /// Convert legacy `scrollMargins` insets into absolute covered edges.
    /// The host supplies the reference bounds for its scroller in clip
    /// coordinates. Upstream uses the intersection of the scroll parent's
    /// bounding box and the window. This does not discover any parent or
    /// apply margins to another scroller. Negative insets are allowed.
    pub fn from_insets(bounds: ScrollRect, insets: ScrollMargins) -> Option<Self> {
        if !bounds.is_valid() {
            return None;
        }
        let edges = Self {
            left: insets.left.map(|left| bounds.left + left),
            top: insets.top.map(|top| bounds.top + top),
            right: insets.right.map(|right| bounds.right - right),
            bottom: insets.bottom.map(|bottom| bounds.bottom - bottom),
        };
        edges.is_finite().then_some(edges)
    }

    fn is_finite(self) -> bool {
        [self.left, self.top, self.right, self.bottom]
            .into_iter()
            .flatten()
            .all(f64::is_finite)
    }

    fn intersect(self, clip: ScrollRect) -> ScrollRect {
        ScrollRect {
            left: self.left.map_or(clip.left, |left| clip.left.max(left)),
            top: self.top.map_or(clip.top, |top| clip.top.max(top)),
            right: self.right.map_or(clip.right, |right| clip.right.min(right)),
            bottom: self
                .bottom
                .map_or(clip.bottom, |bottom| clip.bottom.min(bottom)),
        }
    }
}

type Provider = Arc<dyn Fn(ScrollView<'_>, ScrollRect) -> Option<CoveredMargins> + Send + Sync>;
static COVERED_MARGINS: LazyLock<Facet<Provider, Vec<Provider>>> = LazyLock::new(Facet::collect);

/// Register the geometry of an overlay that covers part of this scroller.
/// Each provider receives the original bounds, without any covered edges
/// applied. For pointer auto-scroll these bounds can use a different scrollport
/// per axis. Return `None` when the overlay does not cover the scrollport.
/// Providers combine by intersection, not addition.
pub fn covered_margins(
    provider: impl Fn(ScrollView<'_>, ScrollRect) -> Option<CoveredMargins> + Send + Sync + 'static,
) -> Extension {
    COVERED_MARGINS.of(Arc::new(provider))
}

impl ScrollView<'_> {
    /// Intercept an ordinary reveal before looking up geometry. The host
    /// must not call this for snapshot restorations. Return `true` when a
    /// handler accepts the request. This does not change a scroll offset.
    pub fn handle_scroll(self, target: ScrollTarget) -> bool {
        let Some(target) = target.clip(self.state.text()) else {
            return false;
        };
        let Ok(handlers) = self.state.context().facet(&SCROLL_HANDLERS) else {
            return false;
        };
        for handler in handlers.iter() {
            match handler(self, target) {
                Ok(true) => return true,
                Ok(false) => {}
                Err(error) => {
                    log_exception(self.state, &error.with_context("scroll handler"));
                }
            }
        }
        false
    }

    /// Plan a default reveal after the host has checked [`Self::handle_scroll`].
    /// Run the covered-edge providers after looking up the target geometry.
    /// For the geometry and result units, see [`ScrollTarget::plan_reveal`].
    pub fn plan_reveal(
        self,
        target: ScrollTarget,
        scroller: FixedScroller,
        coords_at: impl FnMut(usize, Assoc) -> Option<ScrollRect>,
    ) -> Option<ScrollDelta> {
        target.plan_reveal_with_clip(self.state.text(), scroller, coords_at, |scroller| {
            self.clip_scroller(scroller)
        })
    }

    /// Plan one auto-scroll tick for an active pointer selection drag.
    /// Supply the enclosing scrollport's left and right bounds for the X
    /// axis, and the enclosing scrollport's top and bottom bounds for the Y
    /// axis. Use the window bounds on an axis without a scrollable ancestor.
    /// Use the same client coordinates for the bounds and pointer position.
    /// This applies covered edges without running reveal handlers. Return
    /// `None` for invalid input bounds, nonfinite edges or pointer coordinates,
    /// or nonfinite movement. Zero movement is valid.
    ///
    /// A pointer at most six units inside an edge, or past it, activates
    /// that axis. If both edge bands overlap, the left or top edge wins.
    /// Apply the same rule when opposing covered edges cross.
    /// Apply each delta to its own scrollport or window, with no scale
    /// conversion. The host owns gesture routing, the interval (50 ms
    /// upstream), clamping, and repeating hit testing after scrolling.
    pub fn plan_pointer_auto_scroll(
        self,
        bounds: ScrollRect,
        [x, y]: [f64; 2],
    ) -> Option<ScrollDelta> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let clip = self.covered_bounds(bounds)?;
        let delta = ScrollDelta {
            x: pointer_scroll_delta(x, clip.left, clip.right),
            y: pointer_scroll_delta(y, clip.top, clip.bottom),
        };
        (delta.x.is_finite() && delta.y.is_finite()).then_some(delta)
    }

    /// Clip one scroller to its covered edges for a default reveal. Pass
    /// unclipped client bounds in `scroller.clip`. Do not call this after a
    /// handler accepts the reveal or for a snapshot restoration.
    /// Return `None` if the input bounds or an edge are not finite, or if
    /// the intersection crosses its edges. A zero extent is valid.
    pub fn clip_scroller(self, mut scroller: FixedScroller) -> Option<FixedScroller> {
        scroller.clip = self.covered_bounds(scroller.clip)?;
        scroller.clip.is_valid().then_some(scroller)
    }

    fn covered_bounds(self, bounds: ScrollRect) -> Option<ScrollRect> {
        if !bounds.is_valid() {
            return None;
        }
        let providers = self.state.context().facet(&COVERED_MARGINS).ok()?;
        let mut clip = bounds;
        let mut finite = true;
        for edges in providers
            .iter()
            .filter_map(|provider| provider(self, bounds))
        {
            finite &= edges.is_finite();
            clip = edges.intersect(clip);
        }
        finite.then_some(clip)
    }
}

fn pointer_scroll_delta(position: f64, start: f64, end: f64) -> f64 {
    const MARGIN: f64 = 6.0;
    let speed = |outside: f64| outside.max(0.0) * 0.7 + 8.0;
    if position <= start + MARGIN {
        -speed(start - position)
    } else if position >= end - MARGIN {
        speed(position - end)
    } else {
        0.0
    }
}
