//! Run as an external consumer of the extracted crate on a private X11 display.
mod installed;
use gpui::{App, Context, Render, ScrollHandle, Window, WindowOptions, div, prelude::*, px, rgb};
use installed::Installed;

struct Scene {
    session: Installed,
    runs: ScrollHandle,
    stage: usize,
}
impl Scene {
    fn after_frame(&mut self, cx: &mut Context<Self>) -> bool {
        // Wait for layout of the last highlight before dispatching the next edit.
        let n = self.session.spans().as_array().unwrap().len();
        if self.runs.bounds_for_item(n - 1).is_some() {
            self.session.check(self.stage);
            if self.stage == 2 {
                println!("installed-lexer=passed");
                cx.quit();
                return true;
            }
            self.session.edit(self.stage == 1);
            self.stage += 1;
        }
        cx.notify();
        false
    }
}
impl Render for Scene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let units = self.session.view.state().text().to_units();
        let spans = self.session.spans();
        div()
            .id("lexer-runs")
            .h(px(180.))
            .overflow_y_scroll()
            .track_scroll(&self.runs)
            .children(spans.as_array().unwrap().iter().map(|s| {
                let range = s[0].as_u64().unwrap() as usize..s[1].as_u64().unwrap() as usize;
                // Display lone units by value. No replacement character is written to editor state.
                let text: String = char::decode_utf16(units[range].iter().copied())
                    .map(|c| match c {
                        Ok(ch) => ch.to_string(),
                        Err(e) => format!("\\u{:04x}", e.unpaired_surrogate()),
                    })
                    .collect();
                let color = match s[2][0].as_str().unwrap() {
                    "variableName" | "string" => 0x194e87,
                    "atom" | "number" => 0x6932aa,
                    _ => 0x368541,
                };
                div().h(px(20.)).text_color(rgb(color)).child(text)
            }))
    }
}
fn main() {
    let name = std::env::args().nth(1).unwrap();
    let row = installed::rows().find(|r| r["name"] == name).unwrap();
    gpui::Application::new_inaccessible(gpui_platform::current_platform(false)).run(
        move |cx: &mut App| {
            cx.open_window(WindowOptions::default(), |window, cx| {
                cx.new(|cx| {
                    cx.spawn_in(window, async move |weak, cx| {
                        loop {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(50))
                                .await;
                            if weak
                                .update_in(cx, |scene: &mut Scene, _, cx| scene.after_frame(cx))
                                .unwrap()
                            {
                                break;
                            }
                        }
                    })
                    .detach();
                    Scene {
                        session: Installed::new(row),
                        runs: ScrollHandle::new(),
                        stage: 0,
                    }
                })
            })
            .unwrap();
        },
    );
}
