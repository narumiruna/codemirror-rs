use super::appearance::{InfoBounds, InfoPosition};
use gpui::{prelude::*, *};

const FALLBACK_MARGIN: Pixels = px(30.);

/// Width for remeasurement and whether to place the pane below the option.
fn fallback_layout(
    list: Bounds<Pixels>,
    space: Bounds<Pixels>,
    intrinsic: Size<Pixels>,
    rtl: bool,
) -> (Pixels, bool) {
    let above = list.top() - space.top();
    let below = space.bottom() - list.bottom();
    let max_width = if rtl {
        list.right() - space.left()
    } else {
        space.right() - list.left()
    } - FALLBACK_MARGIN;
    (
        intrinsic.width.min(max_width.max(px(0.))),
        below >= intrinsic.height || below > above,
    )
}

/// Measure after the list prepaints so the selected option's real scroll
/// position and the intrinsic size of custom info are both available.
pub(crate) fn pane(
    mut child: AnyElement,
    scroll: ScrollHandle,
    selected: usize,
    space: Bounds<Pixels>,
    rtl: bool,
    position: Option<InfoPosition>,
) -> AnyElement {
    canvas(
        move |_, w, cx| {
            let list = scroll.bounds();
            let mut option = scroll.bounds_for_item(selected)?;
            option.origin.y += scroll.offset().y;
            if option.top() > list.bottom().min(space.bottom()) - px(10.)
                || option.bottom() < list.top().max(space.top()) + px(10.)
            {
                return None;
            }
            let intrinsic = child.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                w,
                cx,
            );
            let info = Bounds::new(Point::default(), intrinsic);
            let p = position.map_or_else(
                || {
                    let left = list.left() - space.left();
                    let right = space.right() - list.right();
                    let to_left = if rtl {
                        left >= intrinsic.width.min(right)
                    } else {
                        right < intrinsic.width.min(left)
                    };
                    if intrinsic.width <= if to_left { left } else { right } {
                        point(
                            if to_left {
                                list.left() - intrinsic.width
                            } else {
                                list.right()
                            },
                            option
                                .top()
                                .min(space.bottom() - intrinsic.height)
                                .max(space.top()),
                        )
                    } else {
                        let (width, place_below) = fallback_layout(list, space, intrinsic, rtl);
                        let measured = child.layout_as_root(
                            size(AvailableSpace::Definite(width), AvailableSpace::MaxContent),
                            w,
                            cx,
                        );
                        point(
                            if rtl {
                                list.right() - FALLBACK_MARGIN - measured.width
                            } else {
                                list.left() + FALLBACK_MARGIN
                            },
                            if place_below {
                                option.bottom()
                            } else {
                                option.top() - measured.height
                            },
                        )
                    }
                },
                |place| {
                    place(InfoBounds {
                        list,
                        option,
                        info,
                        space,
                    })
                },
            );
            child.prepaint_at(p, w, cx);
            Some(child)
        },
        |_, child, w, cx| {
            if let Some(mut c) = child {
                c.paint(w, cx)
            }
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::fallback_layout;
    use gpui::{Bounds, point, px, size};

    #[test]
    fn fallback_layout_is_invariant_under_editor_translation() {
        let intrinsic = size(px(350.), px(240.)); // Too wide for either side.
        for (x, y) in [(0., 0.), (100., 500.)] {
            let space = Bounds::new(point(px(x), px(y)), size(px(400.), px(300.)));
            for (top, below) in [(50., true), (190., false)] {
                let list = Bounds::new(point(px(x + 40.), px(y + top)), size(px(130.), px(60.)));
                let layout = |rtl| fallback_layout(list, space, intrinsic, rtl);
                assert_eq!(layout(false), (px(330.), below));
                assert_eq!(layout(true), (px(140.), below));
            }
        }
    }
}
