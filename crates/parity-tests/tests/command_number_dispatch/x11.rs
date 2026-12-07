use super::*;
use codemirror_rs::{utf16::commands::MeasuredVerticalLayout, view::ScrollRect};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
};
#[path = "live.rs"]
mod live;
struct Control {
    process: Child,
    out: BufReader<ChildStdout>,
    bounds: [f64; 6],
    length: usize,
    exe: PathBuf,
}
impl Control {
    fn open() -> Self {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../commands/tests/fixtures/projected_motion");
        let exe = std::env::temp_dir().join(format!("cm-xtest-{}", std::process::id()));
        assert!(
            Command::new("cc")
                .args(["-Wall", "-Wextra", "-Werror"])
                .arg(dir.join("x11_keys.c"))
                .args(["-lX11", "-l:libXtst.so.6", "-o"])
                .arg(&exe)
                .status()
                .unwrap()
                .success()
        );
        let mut process = Command::new("xvfb-run")
            .args(["-a", "wish"])
            .arg(dir.join("x11.tcl"))
            .arg(&exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(process.stdout.take().unwrap());
        Self {
            process,
            out,
            bounds: [0.; 6],
            length: 0,
            exe,
        }
    }
    fn call(&mut self, command: String) -> String {
        writeln!(self.process.stdin.as_mut().unwrap(), "{command}").unwrap();
        let mut line = String::new();
        assert_ne!(self.out.read_line(&mut line).unwrap(), 0, "{command}");
        line.trim().into()
    }
    fn numbers<const N: usize>(&mut self, q: String) -> [f64; N] {
        self.call(q)
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        self.process.stdin.take();
        let _ = self.process.wait();
        let _ = std::fs::remove_file(&self.exe);
    }
}
impl live::Host for Control {
    fn arrange(&mut self, lines: &[Vec<u16>]) {
        let words = lines
            .iter()
            .map(|s| String::from_utf16(s).unwrap())
            .collect::<Vec<_>>();
        assert!(
            words
                .iter()
                .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphabetic()))
        );
        self.length = words.join("\n").len();
        self.bounds = self.numbers(format!("layout {}", words.join(" ")));
    }
    fn key(&mut self, chord: &str) -> (String, KeyModifiers) {
        let event = self.call(format!("key {chord}"));
        let (sym, mods) = event.split_once(' ').expect("key was not delivered");
        let mods = mods.parse::<u32>().unwrap();
        let name = match sym {
            "Prior" => "PageUp".into(),
            "Next" => "PageDown".into(),
            "Up" | "Down" | "Left" | "Right" => format!("Arrow{sym}"),
            _ => panic!("unexpected {sym}"),
        };
        (
            name,
            KeyModifiers {
                shift: mods & 1 != 0,
                control: mods & 4 != 0,
                alt: mods & 8 != 0,
                ..Default::default()
            },
        )
    }
    fn window_height(&self) -> f64 {
        self.bounds[5]
    }
}
impl MeasuredVerticalLayout for Control {
    fn frame(&self) -> (ScrollRect, f64) {
        let [left, top, right, bottom, h, _] = self.bounds;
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
    fn caret(&mut self, pos: usize, _: Assoc) -> Option<ScrollRect> {
        let [left, top, h] = self.numbers(format!("box {pos}"));
        Some(ScrollRect {
            left,
            right: left,
            top,
            bottom: top + h,
        })
    }
    fn hit(&mut self, x: f64, y: f64, _: Assoc) -> Option<(usize, Assoc)> {
        let (r, _) = self.frame();
        if y < r.top {
            return Some((0, Assoc::After));
        }
        if y > r.bottom {
            return Some((self.length, Assoc::Before));
        }
        let [pos, side] = self.numbers(format!("hit {x} {y}"));
        Some((
            pos as usize,
            if side < 0. {
                Assoc::Before
            } else {
                Assoc::After
            },
        ))
    }
}
#[test]
#[ignore = "requires Tk, Xvfb, XTest, a C compiler and X11 development headers"]
fn signed_motion_on_x11_text() {
    live::run(&mut Control::open(), KeyPlatform::Linux)
}
