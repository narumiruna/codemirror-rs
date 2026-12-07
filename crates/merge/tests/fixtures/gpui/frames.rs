use super::frame_copy::{FrameCopy, measure};
use codemirror_merge::Side;
use gpui::{Context, Render, Window, canvas, div, prelude::*, px, rgb};

pub struct Frames {
    scene: FrameCopy,
    missing: Side,
    bounds: [[f64; 3]; 2],
    round: usize,
}
impl Frames {
    pub fn new(missing: Side) -> Self {
        Self {
            scene: FrameCopy::new(missing),
            missing,
            bounds: [[0.; 3]; 2],
            round: 0,
        }
    }
}
impl Render for Frames {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().relative().size_full();
        for (i, v) in [&self.scene.pair.a, &self.scene.pair.b]
            .into_iter()
            .enumerate()
        {
            let label = if i == 0 { "A" } else { "B" };
            let h = if i == 0 && self.missing == Side::B {
                40.
            } else {
                20.
            };
            let mut pane = div()
                .absolute()
                .top(px(60.))
                .left(px(i as f32 * 110.))
                .w(px(100.))
                .flex()
                .flex_col()
                .child(div().h(px(h)).child(label));
            for s in v.spacers().unwrap().iter() {
                pane = pane.child(div().h(px(s.height as f32)));
            }
            let scene = cx.entity();
            root = root.child(
                pane.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), _, cx| {
                            scene.update(cx, |s, _| {
                                s.bounds[i] = [
                                    f32::from(bounds.size.width) as f64,
                                    f32::from(bounds.origin.y) as f64,
                                    f32::from(bounds.size.height) as f64,
                                ]
                            });
                        },
                    )
                    .absolute()
                    .size_full(),
                ),
            );
        }
        let round = self.round;
        if round < 3 {
            cx.on_next_frame(win, move |s, _, cx| {
                if round != s.round {
                    return;
                }
                assert!(s.bounds.iter().all(|b| b[0] > 0. && b[2] > 0.));
                let axis = |i: usize| s.bounds.map(|b| b[i]);
                measure(&s.scene.pair, axis(0), axis(1), axis(2), round == 0);
                s.round += 1;
                cx.notify();
            });
        } else {
            let id = self
                .scene
                .pair
                .update_revert_controls([0..1, 0..1], |_| Some(0.))
                .unwrap()
                .pop()
                .unwrap()
                .id;
            root = root.child(
                div()
                    .id("frame-copy")
                    .absolute()
                    .left(px(12.))
                    .top(px(10.))
                    .w(px(100.))
                    .h(px(32.))
                    .bg(rgb(0xb8d2ea))
                    .child("Copy A to B")
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let side = if s.missing == Side::A { "a" } else { "b" };
                        println!("frame-copy-{side}\t{}", s.scene.click(&id));
                        if s.missing == Side::A {
                            *s = Self::new(Side::B);
                            cx.notify();
                        } else {
                            cx.quit();
                        }
                    })),
            );
        }
        root
    }
}
