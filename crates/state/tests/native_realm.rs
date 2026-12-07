//! Native providers and the same observations as the opt-in Node host.
use codemirror_state::{
    ConfigMergeError as E, ConfigObject as O, ConfigReadHost, ConfigSymbol, ConfigValue as V,
    LiveConfigObject, combine_config_objects, combine_config_try_values, combine_config_with_host,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
type Events = Arc<Mutex<Vec<Value>>>;
fn key(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn x(v: V) -> O {
    O::from_entries([("x", v)])
}
fn out(r: Result<O, E>) -> Value {
    match r.map(|o| o.get("x")) {
        Ok(V::String(s)) => json!(String::from_utf16(&s).unwrap()),
        Ok(V::BigInt(n)) => json!(n.to_string()),
        Err(E::TypeError(_)) => json!({"error":"TypeError"}),
        Err(E::RangeError(_)) => json!({"error":"RangeError"}),
        v => panic!("{v:?}"),
    }
}
fn run(name: &str, events: &Events) -> Value {
    let empty = O::default();
    let merge = |a, b, r| combine_config_objects(&[x(a), x(b)], &empty, &r);
    match name {
        "intl" => {
            let o = O::boxed_number(1234.5);
            let f = o.get("toLocaleString");
            out(merge(
                V::from("de-DE"),
                V::Object(O::from_entries([("minimumFractionDigits", V::Number(2.))])),
                o.with_hidden_field(&key("x"), f),
            ))
        }
        "replace" => {
            let o = O::boxed_string(&key("baa"));
            let f = o.get("replaceAll");
            let e = events.clone();
            out(merge(
                V::Object(O::regexp(&key("[ab]"), "g").unwrap()),
                O::function(move |r, args| {
                    assert!(r.is_none());
                    let [V::String(s), V::Number(p), V::String(orig)] = args else {
                        panic!()
                    };
                    assert_eq!(orig, &key("baa"));
                    e.lock()
                        .unwrap()
                        .push(json!([String::from_utf16(s).unwrap(), *p as u32]));
                    Ok(V::Number(*p))
                }),
                o.with_hidden_field(&key("x"), f),
            ))
        }
        "delete default" => {
            let parent = O::from_entries([("parent", V::Number(4.))]);
            let live = LiveConfigObject::new(Some(parent));
            live.define(&key("getPlaceholder"), V::Number(1.), true);
            live.define(&key("obsolete"), V::Number(7.), true);
            let defaults = live.object();
            let mut host = ConfigReadHost(|obj: &O, k: &[u16]| -> Result<(), E> {
                if *obj == defaults && k == key("getPlaceholder") {
                    live.delete(&key("obsolete"));
                    events.lock().unwrap().push(json!("delete"));
                }
                Ok(())
            });
            let result = combine_config_with_host(&mut host, &[], &defaults, &empty).unwrap();
            Value::Array(
                result
                    .entries()
                    .map(|(k, v)| {
                        let V::Number(n) = v else { panic!() };
                        json!([String::from_utf16(k).unwrap(), n as i32])
                    })
                    .collect(),
            )
        }
        "throw" => {
            let rules = x(O::function(|_, _| panic!("getter threw before call")));
            let mut host = ConfigReadHost(|obj: &O, k: &[u16]| -> Result<(), E> {
                if *obj == rules {
                    events
                        .lock()
                        .unwrap()
                        .push(json!(String::from_utf16(k).unwrap()));
                    return Err(E::RangeError(k.into()));
                }
                Ok(())
            });
            out(combine_config_with_host(
                &mut host,
                &[x(V::Number(1.)), x(V::Number(2.))],
                &empty,
                &rules,
            ))
        }
        "brand" => {
            let boxed = O::boxed_number(0.25);
            let rules = x(boxed.get("toFixed")).with_prototype(Some(boxed));
            out(merge(V::Number(1.), V::Number(2.), rules))
        }
        "bigint" => {
            let e = events.clone();
            let saved = Arc::new(std::sync::OnceLock::new());
            let expected = saved.clone();
            let rules = x(O::function(move |r, args| {
                e.lock().unwrap().push(json!(r == expected.get()));
                let [V::BigInt(n), V::Symbol(s)] = args else {
                    panic!()
                };
                Ok(V::BigInt(n + s.description().unwrap().len()))
            }));
            saved.set(rules.clone()).unwrap();
            out(merge(
                V::BigInt(4.into()),
                V::Symbol(ConfigSymbol::registered(&key("tag"))),
                rules,
            ))
        }
        "receiver" => {
            let saved = Arc::new(Mutex::new(None));
            let retain = saved.clone();
            let e = events.clone();
            let parent = O::default().with_getter(&key("probe"), true, move |r| {
                e.lock().unwrap().push(json!("probe"));
                *retain.lock().unwrap() = Some(r.clone());
                V::Number(1.)
            });
            let a = O::from_entries([("__proto__", V::Object(parent))]);
            let retain = saved.clone();
            let e = events.clone();
            let b = O::from_entries([("probe", V::Number(1.)), ("later", V::Number(7.))])
                .with_getter(&key("final"), true, move |_| {
                    let o = retain.lock().unwrap().clone().unwrap();
                    assert_eq!(o.get("later"), V::Number(7.));
                    e.lock().unwrap().push(json!(7));
                    V::Object(o)
                });
            let result = combine_config_objects(
                &[a, b],
                &empty,
                &O::from_entries([("__proto__", O::combiner(|_, _, b| b.clone()))]),
            )
            .unwrap();
            json!([
                saved.lock().unwrap().as_ref() == Some(&result),
                result.get("final") == V::Object(result.clone()),
                7
            ])
        }
        "iterator close" | "iterator throws" => iterator(name, events),
        _ => panic!("unknown case"),
    }
}
struct Cleanup(Events);
impl Drop for Cleanup {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(json!("finally"));
    }
}
fn iterator(name: &str, e: &Events) -> Value {
    #[derive(Debug)]
    enum Failure {
        Next,
        Merge(E),
    }
    impl From<E> for Failure {
        fn from(e: E) -> Self {
            Self::Merge(e)
        }
    }
    let cleanup = Cleanup(e.clone());
    let mut step = 0;
    let items = std::iter::from_fn(move || {
        let _guard = &cleanup;
        e.lock().unwrap().push(json!("next"));
        step += 1;
        Some(match step {
            1 => {
                let e = e.clone();
                Ok(V::Object(O::default().with_getter(
                    &key("x"),
                    true,
                    move |_| {
                        e.lock().unwrap().push(json!("get"));
                        V::Number(1.)
                    },
                )))
            }
            2 if name == "iterator throws" => Err(Failure::Next),
            2 => Ok(V::Object(x(V::Number(2.)))),
            _ => panic!("eager next"),
        })
    });
    let e = e.clone();
    let rules = x(O::function(move |_, _| {
        e.lock().unwrap().push(json!("rule"));
        Err(E::RangeError(key("x")))
    }));
    match combine_config_try_values(items, &V::Null, &V::Object(rules)) {
        Err(Failure::Next) => json!({"error":"SyntaxError"}),
        Err(Failure::Merge(e)) => out(Err(e)),
        _ => panic!(),
    }
}
#[test]
fn native_realm_witnesses_match_the_archive() {
    for line in include_str!("fixtures/config_realm.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let events = Events::default();
        assert_eq!(
            run(row["name"].as_str().unwrap(), &events),
            row["result"],
            "{line}"
        );
        assert_eq!(json!(*events.lock().unwrap()), row["events"], "{line}");
    }
}
