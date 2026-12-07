use super::appearance::{InfoBounds, InfoPosition};
use gpui::{prelude::*, *};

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
                        let below = space.bottom() - list.bottom();
                        let margin = px(30.);
                        let max_width = if rtl {
                            list.right()
                        } else {
                            space.right() - list.left()
                        } - margin;
                        let measured = child.layout_as_root(
                            size(
                                AvailableSpace::Definite(
                                    intrinsic.width.min(max_width.max(px(0.))),
                                ),
                                AvailableSpace::MaxContent,
                            ),
                            w,
                            cx,
                        );
                        point(
                            if rtl {
                                list.right() - margin - measured.width
                            } else {
                                list.left() + margin
                            },
                            if below >= intrinsic.height || below > list.top() {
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
