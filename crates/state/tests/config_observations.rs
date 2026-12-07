use codemirror_state::{
    ConfigMergeError, ConfigMergeHost, ConfigObject as Object, ConfigValue as V,
    OrdinaryConfigHost, combine_config_with_host,
};
use serde_json::{Value, json};

#[derive(Debug)]
enum Error {
    Trap,
    Merge(ConfigMergeError),
}
impl From<ConfigMergeError> for Error {
    fn from(e: ConfigMergeError) -> Self {
        Self::Merge(e)
    }
}

struct Host {
    input: Object,
    rules: Object,
    defaults: Object,
    parent: Object,
    sum: V,
    late_deleted: bool,
    stored: f64,
    fail: usize,
    events: Vec<String>,
}

impl Host {
    fn see(&mut self, event: impl Into<String>) -> Result<(), Error> {
        self.events.push(event.into());
        if self.events.len() == self.fail {
            Err(Error::Trap)
        } else {
            Ok(())
        }
    }

    fn trap(&mut self, obj: &Object, op: &str) -> Result<(), Error> {
        let label = if obj == &self.input {
            "input"
        } else if obj == &self.rules {
            "rules"
        } else if obj == &self.defaults {
            "default"
        } else {
            return Ok(());
        };
        self.see(format!("{label}.{op}"))
    }
}

impl ConfigMergeHost for Host {
    type Object = Object;
    type Value = V;
    type Error = Error;

    fn new_result(&mut self) -> Object {
        OrdinaryConfigHost.new_result()
    }
    fn own_keys(&mut self, obj: &Object) -> Result<Vec<Vec<u16>>, Error> {
        self.trap(obj, "keys")?;
        Ok(OrdinaryConfigHost.own_keys(obj)?)
    }
    fn own_enumerable(&mut self, obj: &Object, key: &[u16]) -> Result<Option<bool>, Error> {
        let k = String::from_utf16(key).unwrap();
        self.trap(obj, &format!("desc:{k}"))?;
        if obj == &self.input && k == "late" && self.late_deleted {
            return Ok(None);
        }
        Ok(OrdinaryConfigHost.own_enumerable(obj, key)?)
    }
    fn get(&mut self, obj: &Object, key: &[u16]) -> Result<Option<V>, Error> {
        let k = String::from_utf16(key).unwrap();
        self.trap(obj, &format!("get:{k}"))?;
        if obj == &self.input && k == "first" {
            self.see("getter:first")?;
            self.late_deleted = true;
        } else if obj == &self.input && k == "late" && self.late_deleted {
            return Ok(None);
        } else if obj == &self.rules && k == "x" {
            self.see("getter:rule")?;
        } else if obj.prototype() == Some(&self.parent) && k == "x" {
            self.see("get:x")?;
            return Ok(Some(V::Number(self.stored)));
        }
        Ok(OrdinaryConfigHost.get(obj, key)?)
    }
    fn set(&mut self, obj: &mut Object, key: &[u16], value: Option<V>) -> Result<(), Error> {
        if obj.prototype() == Some(&self.parent) && key == [u16::from(b'x')] {
            let Some(V::Number(n)) = value else {
                panic!("setter value")
            };
            self.see(format!("set:x:{n}"))?;
            self.stored = n;
            Ok(())
        } else {
            Ok(OrdinaryConfigHost.set(obj, key, value)?)
        }
    }
    fn call(
        &mut self,
        f: Option<V>,
        receiver: &Object,
        key: &[u16],
        a: V,
        b: V,
    ) -> Result<Option<V>, Error> {
        assert_eq!(receiver, &self.rules);
        if f.as_ref() == Some(&self.sum) {
            let (V::Number(a), V::Number(b)) = (&a, &b) else {
                panic!("sum args")
            };
            self.see(format!("call:{a}:{b}"))?;
        }
        Ok(OrdinaryConfigHost.call(f, receiver, key, a, b)?)
    }
    fn for_in(
        &mut self,
        obj: &Object,
        mut visit: impl FnMut(&mut Self, &[u16]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        // This defaults proxy has a null prototype. Check each descriptor
        // when the next key is requested, not before the first default read.
        let keys = self.own_keys(obj)?;
        self.trap(obj, "proto")?;
        assert!(obj.prototype().is_none());
        for key in keys {
            if self.own_enumerable(obj, &key)? == Some(true) {
                visit(self, &key)?;
            }
        }
        Ok(())
    }
}

#[test]
fn property_observations_and_first_exception_match_pin() {
    for line in include_str!("fixtures/config_observations.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let parent = Object::default().with_prototype(None);
        let seed = Object::from_entries([("__proto__", V::Object(parent.clone()))]);
        let input = Object::from_entries([
            ("first", V::Number(1.)),
            ("late", V::Number(77.)),
            ("x", V::Number(2.)),
        ])
        .with_hidden_field(&"hidden".encode_utf16().collect::<Vec<_>>(), V::Null);
        let sum = Object::combiner(|_, a, b| match (a, b) {
            (V::Number(a), V::Number(b)) => V::Number(a + b),
            _ => panic!(),
        });
        let mut rules =
            Object::from_entries([("__proto__", Object::combiner(|_, _, b| b.clone()))]);
        if row["mode"] != "missing" {
            rules = rules.with_hidden_field(
                &[120],
                if row["mode"] == "notCallable" {
                    V::Number(1.)
                } else {
                    sum.clone()
                },
            );
        }
        let defaults = Object::from_entries([
            ("first", V::Number(99.)),
            ("late", V::Number(4.)),
            ("last", V::Number(8.)),
        ])
        .with_prototype(None);
        let mut host = Host {
            input: input.clone(),
            rules: rules.clone(),
            defaults: defaults.clone(),
            parent: parent.clone(),
            sum,
            late_deleted: false,
            stored: 10.,
            fail: row["fail"].as_u64().unwrap() as usize,
            events: Vec::new(),
        };
        let result = match combine_config_with_host(&mut host, &[seed, input], &defaults, &rules) {
            Ok(obj) => {
                assert_eq!(obj.prototype(), Some(&parent));
                Value::Array(
                    obj.entries()
                        .map(|(k, v)| {
                            let V::Number(n) = v else { panic!() };
                            json!([String::from_utf16(k).unwrap(), n as i32])
                        })
                        .collect(),
                )
            }
            Err(Error::Trap) => json!("host exception"),
            Err(Error::Merge(ConfigMergeError::Conflict(k))) if k == [120] => json!("conflict"),
            Err(Error::Merge(ConfigMergeError::NotCallable(k))) if k == [120] => {
                json!("not callable")
            }
            Err(e) => panic!("{e:?}"),
        };
        assert_eq!(json!(host.events), row["events"], "{row}");
        assert_eq!(host.stored, row["stored"].as_f64().unwrap());
        assert_eq!(result, row["result"], "{row}");
    }
}
