use super::{MountedWidget, Widget};
use crate::layout::Frame;
use gpui::{prelude::*, *};
use std::ops::Range;

struct Instance {
    id: usize,
    range: Range<usize>,
    widget: Widget,
    host: Option<Box<dyn MountedWidget>>,
    block: bool,
}

#[derive(Default)]
pub(crate) struct WidgetTree {
    instances: Vec<Instance>,
    next_id: usize,
}
impl WidgetTree {
    pub fn prepaint(
        &mut self,
        frame: &Frame,
        origin: [f64; 2],
        clip: Bounds<Pixels>,
        w: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut old: Vec<_> = self.instances.drain(..).map(Some).collect();
        let mut entries = vec![];
        // Reserve surviving handles before offering an old host to a changed
        // description at the same position. Multiple copies need separate hosts.
        for (range, d, bounds) in &frame.widgets {
            let Some(widget) = d.widget_value() else {
                continue;
            };
            let block = d.block_placement().is_some();
            let same = |i: &Instance| i.block == block && i.widget == *widget;
            let at = old
                .iter()
                .position(|s| s.as_ref().is_some_and(|i| same(i) && i.range == *range))
                .or_else(|| old.iter().position(|s| s.as_ref().is_some_and(same)));
            entries.push((range, widget, bounds, block, at.and_then(|i| old[i].take())));
        }
        let mut elements = vec![];
        for (range, widget, &[x, y, width, height], block, same) in entries {
            let mut instance = same
                .or_else(|| {
                    let slot = old.iter_mut().find(|s| {
                        s.as_ref().is_some_and(|i| {
                            i.block == block
                                && i.range == *range
                                && i.widget.0.as_ref().type_id() == widget.0.as_ref().type_id()
                        })
                    })?;
                    let mut i = slot.take()?;
                    i.host
                        .as_mut()?
                        .update(widget.0.as_ref(), w, cx)
                        .then_some(i)
                })
                .unwrap_or_else(|| {
                    self.next_id += 1;
                    Instance {
                        id: self.next_id,
                        range: range.clone(),
                        block,
                        widget: widget.clone(),
                        host: widget.0.mount(w, cx),
                    }
                });
            instance.widget = widget.clone();
            instance.range = range.clone();
            if let Some(host) = &mut instance.host {
                let origin = point(px(origin[0] as f32 + x), px(origin[1] as f32 + y));
                let mut el = div()
                    .id(("cm-widget", instance.id))
                    .w(px(width))
                    .h(px(height))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(host.element(w, cx))
                    .into_any_element();
                w.with_content_mask(Some(ContentMask { bounds: clip }), |w| {
                    el.prepaint_as_root(
                        origin,
                        size(
                            AvailableSpace::Definite(px(width)),
                            AvailableSpace::Definite(px(height)),
                        ),
                        w,
                        cx,
                    );
                });
                elements.push(el);
            }
            self.instances.push(instance);
        }
        elements
    }
    pub fn is_element(&self, index: usize) -> bool {
        self.instances.get(index).is_some_and(|i| i.host.is_some())
    }
}
