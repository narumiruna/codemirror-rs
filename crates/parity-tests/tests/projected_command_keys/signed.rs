use super::{Assoc, Host, KeyEvent, KeyModifiers, KeyPlatform, ScrollRect, json};
use codemirror_rs::utf16::commands::MeasuredVerticalLayout;
#[path = "../command_number_dispatch/live.rs"]
mod live;
struct Control {
    host: Host,
    frame: [f64; 5],
    height: f64,
    end: usize,
}
impl live::Host for Control {
    fn arrange(&mut self, doc: &[Vec<u16>]) {
        let mut pos = 0;
        let lines=doc.iter().map(|s|{let from=pos;let to=from+s.len();pos=to+1;json!({"from":from,"to":to,"runs":[{"from":from,"to":to,"text":String::from_utf16(s).unwrap()}]})}).collect::<Vec<_>>();
        self.end = pos - 1;
        let out = self
            .host
            .call(json!({"op":"layout","width":200,"rtl":false,"lines":lines}));
        self.frame = serde_json::from_value(out[0]["frame"].clone()).unwrap();
        self.height = self.host.call(json!({"op":"viewport"}))[0]
            .as_f64()
            .unwrap();
    }
    fn key(&mut self, chord: &str) -> (String, KeyModifiers) {
        let (code, shift, control, alt): (u16, bool, bool, bool) =
            serde_json::from_value(self.host.call(json!({"op":"key","chord":chord}))).unwrap();
        let key = KeyEvent::from_legacy_key_code(
            None,
            code,
            KeyModifiers {
                shift,
                control,
                alt,
                ..Default::default()
            },
            KeyPlatform::Windows,
        );
        (key.name.into(), key.modifiers)
    }
    fn window_height(&self) -> f64 {
        self.height
    }
}
impl MeasuredVerticalLayout for Control {
    fn frame(&self) -> (ScrollRect, f64) {
        let [left, top, right, bottom, h] = self.frame;
        (
            ScrollRect {
                left,
                top,
                right,
                bottom,
            },
            h,
        )
    }
    fn caret(&mut self, pos: usize, side: Assoc) -> Option<ScrollRect> {
        let [left, top, h] = self.host.bounds(pos, side);
        Some(ScrollRect {
            left,
            right: left,
            top,
            bottom: top + h,
        })
    }
    fn hit(&mut self, x: f64, y: f64, _: Assoc) -> Option<(usize, Assoc)> {
        let (r, _) = self.frame();
        Some(if y < r.top {
            (0, Assoc::After)
        } else if y > r.bottom {
            (self.end, Assoc::Before)
        } else {
            self.host.hit(x, y)
        })
    }
}
#[test]
fn signed_motion_on_arranged_wpf_text() {
    live::run(
        &mut Control {
            host: Host::open(),
            frame: [0.; 5],
            height: 0.,
            end: 0,
        },
        KeyPlatform::Windows,
    )
}
