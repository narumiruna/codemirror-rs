use codemirror_state::{
    ConfigMergeError as Error, ConfigObject as O, ConfigSymbol, ConfigValue as V,
    combine_config_objects,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn value(v: &Value) -> V {
    if let Some(n) = v["number"].as_str() {
        return V::Number(n.parse().unwrap());
    }
    if let Some(n) = v["bigint"].as_str() {
        return V::BigInt(n.parse().unwrap());
    }
    if let Some(n) = v["boxedBigInt"].as_str() {
        return V::Object(V::BigInt(n.parse().unwrap()).boxed());
    }
    if let Some(s) = v["symbol"].as_str() {
        return V::Symbol(ConfigSymbol::new(Some(s.encode_utf16().collect())));
    }
    if v["units"].is_array() {
        return V::String(serde_json::from_value(v["units"].clone()).unwrap());
    }
    match v {
        Value::Object(m) => V::Object(O::from_entries(m.iter().map(|(k, v)| (k, value(v))))),
        Value::String(s) => V::from(s.as_str()),
        Value::Number(n) => V::Number(n.as_f64().unwrap()),
        Value::Bool(b) => V::Bool(*b),
        Value::Null => V::Null,
        _ => unreachable!(),
    }
}
fn report(v: &V) -> Value {
    match v {
        V::Object(o) => Value::Object(
            o.entries()
                .filter(|(_, v)| *v != V::Undefined)
                .map(|(k, v)| (String::from_utf16(k).unwrap(), report(&v)))
                .collect(),
        ),
        V::Number(n) => json!(*n as i64),
        V::String(s) => json!(String::from_utf16(s).unwrap()),
        V::Undefined | V::Null => Value::Null,
        _ => unreachable!(),
    }
}
#[test]
fn native_calls_match_the_archive() {
    for line in include_str!("fixtures/native_config.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let receiver = value(&row["box"]).boxed();
        let op = row["op"].as_str().unwrap();
        let f = if op == "Number" {
            receiver.get("constructor")
        } else if op.starts_with("parse") || op.starts_with("from") {
            receiver.get("constructor").boxed().get(op)
        } else {
            receiver.get(if op == "intl" { "toLocaleString" } else { op })
        };
        let rules = receiver.with_hidden_field(&[120], f);
        let a = if let Some(p) = row["a"]["pattern"].as_str() {
            V::Object(
                O::regexp(
                    &p.encode_utf16().collect::<Vec<_>>(),
                    row["a"]["flags"].as_str().unwrap(),
                )
                .unwrap(),
            )
        } else {
            value(&row["a"])
        };
        let events = Arc::new(Mutex::new(Vec::<Value>::new()));
        let b = if !row["b"]["callback"].is_null() {
            let fail = row["b"]["callback"] == "throw";
            let events = events.clone();
            O::function(move |receiver, args| {
                let mut event = vec![json!(receiver.is_none())];
                event.extend(args.iter().map(|v| report(v)));
                events.lock().unwrap().push(Value::Array(event));
                if fail {
                    return Err(Error::RangeError(vec![120]));
                }
                Ok((*args[args.len()
                    - if matches!(args.last(), Some(V::Object(_))) {
                        3
                    } else {
                        2
                    }])
                .clone())
            })
        } else if let Some(opts) = row["b"]["observe"].as_object() {
            let mut o = O::default();
            for (k, v) in opts {
                let event = json!(k);
                let v = value(v);
                let events = events.clone();
                o = o.with_getter(&k.encode_utf16().collect::<Vec<_>>(), true, move |_| {
                    events.lock().unwrap().push(event.clone());
                    v.clone()
                });
            }
            V::Object(o)
        } else {
            value(&row["b"])
        };
        let inputs = [a, b].map(|v| O::from_entries([("x", v)]));
        let actual =
            match combine_config_objects(&inputs, &O::default(), &rules).map(|o| o.get("x")) {
                Ok(V::String(s)) => json!(s),
                Ok(V::Bool(b)) => json!(b),
                Ok(V::Undefined) => Value::Null,
                Ok(V::Number(n)) => json!(if n == 0. && n.is_sign_negative() {
                    "-0".into()
                } else if n.is_infinite() {
                    if n.is_sign_negative() {
                        "-Infinity".into()
                    } else {
                        "Infinity".into()
                    }
                } else {
                    n.to_string()
                }),
                Err(Error::TypeError(k)) if k == [120] => json!({"error":"TypeError"}),
                Err(Error::RangeError(k)) if k == [120] => json!({"error":"RangeError"}),
                other => panic!("{line}: {other:?}"),
            };
        assert_eq!(actual, row["result"], "{line}");
        assert_eq!(json!(*events.lock().unwrap()), row["events"], "{line}");
    }
}
