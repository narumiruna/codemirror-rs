use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

pub struct Wpf(Child, ChildStdin, BufReader<ChildStdout>);
impl Wpf {
    pub fn new() -> Self {
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-STA",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/live_merge.ps1"),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self(child, input, output)
    }
    pub fn request(&mut self, value: Value) -> Value {
        writeln!(self.1, "{value}").unwrap();
        self.1.flush().unwrap();
        let mut reply = String::new();
        self.2.read_line(&mut reply).unwrap();
        serde_json::from_str(&reply)
            .unwrap_or_else(|_| panic!("invalid host reply to {}: {reply:?}", value["op"]))
    }
}
impl Drop for Wpf {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
