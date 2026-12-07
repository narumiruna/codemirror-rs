//! Run the pinned handoff in an X11 window. Separate GPUI timers deliver the
//! callbacks. The replay supplies elapsed time so host load cannot change debt.
mod stylesheet_handoff;
use gpui::{App, Context, Render, Window, WindowOptions, div, prelude::*};
use serde_json::Value;
use std::time::Duration;
use stylesheet_handoff::Handoff;

struct Host(Handoff);
impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Stylesheet parse worker")
    }
}
fn main() {
    let mut args = std::env::args().skip(1);
    let rows = std::fs::read_to_string(args.next().unwrap()).unwrap();
    let dialect = args.next().unwrap();
    let pin = rows
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|r| r["dialect"] == dialect)
        .unwrap();
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        move |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |window, cx| {
                cx.new(|cx| {
                    cx.spawn_in(window, async move |host: gpui::WeakEntity<Host>, cx| {
                        for phase in 0..5 {
                            cx.background_executor()
                                .timer(Duration::from_millis(20))
                                .await;
                            host.update_in(cx, |host, _, cx| match phase {
                                0 => host.0.spend(),
                                1 => host.0.switch(),
                                n => {
                                    host.0.credit(n - 1);
                                    if n == 4 {
                                        println!("CSS -> {dialect}: pin matched");
                                        cx.quit();
                                    }
                                }
                            })
                            .unwrap();
                        }
                    })
                    .detach();
                    Host(Handoff::new(pin))
                })
            })
            .unwrap();
        },
    );
}
