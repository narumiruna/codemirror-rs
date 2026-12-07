use super::Assoc;
use std::{
    fmt::Write as _,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
};

pub struct Host {
    process: Child,
    output: BufReader<ChildStdout>,
}
impl Host {
    pub fn open(script: &str) -> Self {
        let mut process = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Sta", "-File", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(process.stdout.take().unwrap());
        Self { process, output }
    }
    pub fn request(&mut self, request: String) -> String {
        writeln!(self.process.stdin.as_mut().unwrap(), "{request}").unwrap();
        let mut response = String::new();
        assert_ne!(
            self.output.read_line(&mut response).unwrap(),
            0,
            "host closed on {request}"
        );
        response.trim_end().to_owned()
    }
    pub fn word(&mut self, units: &[u16], dir: Assoc) -> Option<usize> {
        let response = self.request(format!("word {} {}", hex(units), side(dir)));
        (response != "-1").then(|| response.parse().unwrap())
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.process.stdin.take();
        let _ = self.process.wait();
    }
}
pub fn hex(units: &[u16]) -> String {
    let mut text = String::new();
    for u in units {
        write!(text, "{u:04x}").unwrap();
    }
    text
}
pub fn side(direction: Assoc) -> &'static str {
    if direction == Assoc::After {
        "after"
    } else {
        "before"
    }
}
