//! Opt-in host integration. The JS process owns values and descriptors but
//! never receives a merge request. The library schedules each operation.
use codemirror_state::{
    ConfigIterableHost, ConfigMergeError, ConfigMergeHost, combine_config_iter_with_host,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};
struct Realm {
    child: Child,
    writer: ChildStdin,
    reader: BufReader<ChildStdout>,
}
impl Drop for Realm {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Realm {
    fn start() -> Self {
        let mut child = Command::new("node")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/config_realm.mjs"
            ))
            .arg("--host")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            writer: child.stdin.take().unwrap(),
            reader: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }
    fn op(&mut self, op: Value) -> Result<Value, Error> {
        writeln!(self.writer, "{op}").unwrap();
        self.writer.flush().unwrap();
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        let mut r: Value = serde_json::from_str(&line).unwrap();
        match r.get("error") {
            Some(error) => Err(Error(error.as_str().unwrap().to_owned())),
            None => Ok(r["ok"].take()),
        }
    }
}
#[derive(Debug)]
struct Error(String);
impl From<ConfigMergeError> for Error {
    fn from(e: ConfigMergeError) -> Self {
        Self(format!("{e:?}"))
    }
}
struct Handle {
    id: u64,
    eq: Option<u64>,
}
impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        self.eq.is_some() && self.eq == other.eq
    }
}
fn handle(v: Value) -> Option<Handle> {
    Some(Handle {
        id: v.get("id")?.as_u64().unwrap(),
        eq: v["eq"].as_u64(),
    })
}
impl ConfigMergeHost for Realm {
    type Object = u64;
    type Value = Handle;
    type Error = Error;
    fn new_result(&mut self) -> u64 {
        self.op(json!(["new"])).unwrap().as_u64().unwrap()
    }
    fn own_keys(&mut self, o: &u64) -> Result<Vec<Vec<u16>>, Error> {
        Ok(serde_json::from_value(self.op(json!(["keys", o]))?).unwrap())
    }
    fn own_enumerable(&mut self, o: &u64, k: &[u16]) -> Result<Option<bool>, Error> {
        Ok(self.op(json!(["own", o, k]))?.as_bool())
    }
    fn get(&mut self, o: &u64, k: &[u16]) -> Result<Option<Handle>, Error> {
        Ok(handle(self.op(json!(["get", o, k]))?))
    }
    fn set(&mut self, o: &mut u64, k: &[u16], v: Option<Handle>) -> Result<(), Error> {
        self.op(json!(["set", o, k, v.map(|v| v.id)]))?;
        Ok(())
    }
    fn call(
        &mut self,
        f: Option<Handle>,
        o: &u64,
        _: &[u16],
        a: Handle,
        b: Handle,
    ) -> Result<Option<Handle>, Error> {
        Ok(handle(self.op(json!([
            "call",
            f.map(|v| v.id),
            o,
            a.id,
            b.id
        ]))?))
    }
    fn for_in(
        &mut self,
        o: &u64,
        mut visit: impl FnMut(&mut Self, &[u16]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let it = self.op(json!(["iter", o]))?;
        loop {
            let k = self.op(json!(["next", it]))?;
            if k.is_null() {
                return Ok(());
            }
            let k: Vec<u16> = serde_json::from_value(k).unwrap();
            visit(self, &k)?;
        }
    }
}
impl ConfigIterableHost for Realm {
    fn for_of(
        &mut self,
        o: &u64,
        mut visit: impl FnMut(&mut Self, &u64) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let i = self.op(json!(["of", o]))?;
        while let Some(item) = self.op(json!(["item", i]))?.as_u64() {
            if let Err(error) = visit(self, &item) {
                let _ = self.op(json!(["close", i]));
                return Err(error);
            }
        }
        Ok(())
    }
}
#[test]
#[ignore = "requires Node for a live ECMAScript property host"]
fn real_realm_property_operations_replay_the_pinned_merge() {
    let mut realm = Realm::start();
    for line in include_str!("fixtures/config_realm.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let (inputs, defaults, rules): (u64, u64, u64) =
            serde_json::from_value(realm.op(json!(["begin", row["name"]])).unwrap()).unwrap();
        let actual = match combine_config_iter_with_host(&mut realm, &inputs, &defaults, &rules) {
            Ok(o) => realm.op(json!(["finish", o])).unwrap(),
            Err(e) => json!([{ "error": e.0 },realm.op(json!(["events"])).unwrap()]),
        };
        assert_eq!(
            actual,
            json!([row["result"], row["events"]]),
            "{}",
            row["name"]
        );
    }
}
