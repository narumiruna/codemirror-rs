use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use codemirror_state::utf16::{
    ConfigMergeError, ConfigObject, ConfigValue as V, combine_config_objects,
};
use serde_json::{Value, json};

const CORPUS: &str = include_str!("fixtures/config_prototype.jsonl");

fn units(k: &str) -> Vec<u16> {
    if k == "$high" {
        vec![0xd800]
    } else {
        k.encode_utf16().collect()
    }
}
fn label(k: &[u16]) -> String {
    if k == [0xd800] {
        "$high".into()
    } else {
        String::from_utf16(k).unwrap()
    }
}

type Tokens = BTreeMap<String, V>;
fn tokens(names: &Value) -> Tokens {
    let empty = ConfigObject::default();
    let mut tokens = Tokens::from([
        ("a".into(), V::Object(ConfigObject::default())),
        ("b".into(), V::Object(ConfigObject::default())),
        (
            "parent".into(),
            V::Object(ConfigObject::from_entries([("inherited", V::Number(7.))])),
        ),
        (
            "shadow".into(),
            V::Object(ConfigObject::from_entries([("__proto__", V::Undefined)])),
        ),
        (
            "Object.prototype".into(),
            V::Object(empty.prototype().unwrap().clone()),
        ),
        ("string".into(), V::String(vec![0xd800])),
        ("objectTag".into(), V::from("[object Object]")),
        ("undef".into(), V::Undefined),
        ("null".into(), V::Null),
        ("-0".into(), V::Number(-0.)),
        ("NaN".into(), V::Number(f64::NAN)),
    ]);
    for name in names
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .filter(|&s| s != "__proto__")
    {
        tokens.insert(format!("method:{name}"), empty.get(name));
    }
    tokens
}
fn encode(tokens: &Tokens, v: &V) -> Value {
    match v {
        V::Number(n) if n.is_nan() => json!("NaN"),
        V::Number(n) if n.to_bits() == (-0f64).to_bits() => json!("-0"),
        V::Number(n) => json!(*n as i64),
        V::Bool(b) => json!(b),
        _ => json!(tokens.iter().find(|(_, known)| *known == v).unwrap().0),
    }
}
fn decode(tokens: &Tokens, v: &Value) -> V {
    v.as_f64()
        .map(V::Number)
        .unwrap_or_else(|| tokens[v.as_str().unwrap()].clone())
}

type Calls = Arc<Mutex<Vec<Value>>>;
fn object(spec: &Value, rules: bool, tokens: &Arc<Tokens>, calls: &Calls) -> ConfigObject {
    if spec == "stock" {
        return ConfigObject::default().prototype().unwrap().clone();
    }
    let entries = |fields: &Value| {
        fields
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| {
                let key = entry[0].as_str().unwrap().to_owned();
                let k = units(&key);
                let token = &entry[1];
                let value = if rules
                    && matches!(token.as_str(), Some("next" | "keep" | "reset" | "receiver"))
                {
                    let op = token.as_str().unwrap().to_owned();
                    let (calls, tokens) = (calls.clone(), tokens.clone());
                    ConfigObject::combiner(move |receiver, a, b| {
                        calls.lock().unwrap().push(json!([
                            key,
                            encode(&tokens, a),
                            encode(&tokens, b)
                        ]));
                        match op.as_str() {
                            "receiver" => receiver.get("fallback"),
                            "next" => b.clone(),
                            "keep" => a.clone(),
                            "reset" => V::Undefined,
                            _ => panic!("{op}"),
                        }
                    })
                } else {
                    decode(tokens, token)
                };
                (k, value)
            })
            .collect::<Vec<_>>()
    };
    let mut obj = ConfigObject::from_unit_entries(entries(&spec["own"]));
    for (k, v) in entries(&spec["hidden"]) {
        obj = obj.with_hidden_field(&k, v);
    }
    if let Some(parent) = spec.get("parent") {
        obj = obj.with_prototype(Some(object(parent, rules, tokens, calls)));
    }
    obj
}

#[test]
fn ordinary_object_merge_matches_pin() {
    let mut rows = CORPUS
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../docs/codemirror-upstream-exports.json"
    ))
    .unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "@codemirror/state")
        .unwrap();
    assert_eq!(
        header["pin"],
        json!([pin["name"], pin["version"], pin["verifiedIntegrity"]])
    );
    assert_eq!(header["exports"], pin["modules"][0]["exports"]);
    let keys = codemirror_state::ConfigMergeHost::own_keys(
        &mut codemirror_state::OrdinaryConfigHost,
        ConfigObject::default().prototype().unwrap(),
    )
    .unwrap();
    assert_eq!(
        json!(keys.iter().map(|k| label(k)).collect::<Vec<_>>()),
        header["names"]
    );
    let tokens = Arc::new(tokens(&header["names"]));
    for row in rows {
        let calls = Calls::default();
        let configs: Vec<_> = row["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|spec| object(spec, false, &tokens, &calls))
            .collect();
        let defaults = object(&row["defaults"], false, &tokens, &calls);
        let rules = object(&row["rules"], true, &tokens, &calls);
        let result = match combine_config_objects(&configs, &defaults, &rules) {
            Ok(obj) => {
                let entries: Vec<_> = obj
                    .entries()
                    .map(|(k, v)| json!([label(k), encode(&tokens, &v)]))
                    .collect();
                let prototype = obj.prototype().cloned().map_or(V::Null, V::Object);
                let (own, reads): (Vec<_>, Vec<_>) = row["probes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|probe| {
                        let key = units(probe.as_str().unwrap());
                        (
                            obj.has_own_units(&key),
                            encode(&tokens, &obj.get_units(&key)),
                        )
                    })
                    .unzip();
                json!({"entries": entries, "prototype": encode(&tokens, &prototype), "own": own, "reads": reads})
            }
            Err(
                ConfigMergeError::UnsupportedMethod(k)
                | ConfigMergeError::TypeError(k)
                | ConfigMergeError::RangeError(k),
            ) => {
                panic!("unexpected opaque method: {}", label(&k))
            }
            Err(ConfigMergeError::Conflict(k)) => json!({"conflict": label(&k)}),
            Err(ConfigMergeError::NotCallable(k)) => json!({"notCallable": label(&k)}),
        };
        assert_eq!(result, row["result"], "{}", row["name"]);
        assert_eq!(
            json!(*calls.lock().unwrap()),
            row["calls"],
            "{} calls",
            row["name"]
        );
    }
}

#[test]
fn invoking_the_stock_to_string_rule_uses_the_receiver() {
    let defaults = ConfigObject::default();
    let proto = defaults.prototype().unwrap();
    assert!(proto.has_own("toString"));
    assert!(!defaults.has_own("toString"));
    let input = ConfigObject::from_entries([("toString", V::Bool(false))]);
    let own = ConfigObject::from_entries([("toString", defaults.get("toString"))]);
    for rules in [proto, &own] {
        assert_eq!(
            combine_config_objects(std::slice::from_ref(&input), &defaults, rules)
                .unwrap()
                .get("toString"),
            V::from("[object Object]")
        );
    }
}

#[test]
fn object_constructor_returns_a_number_wrapper_not_a_plain_object() {
    let header: Value = serde_json::from_str(CORPUS.lines().next().unwrap()).unwrap();
    assert_eq!(header["boxed"], json!([true, 7]));
    let defaults = ConfigObject::default();
    let inputs = [7., 8.].map(|n| ConfigObject::from_entries([("x", V::Number(n))]));
    let rules = ConfigObject::from_entries([("x", defaults.get("constructor"))]);
    let V::Object(boxed) = combine_config_objects(&inputs, &defaults, &rules)
        .unwrap()
        .get("x")
    else {
        panic!("expected object");
    };
    assert_eq!(boxed.number_value(), header["boxed"][1].as_f64());
    assert_eq!(
        boxed.prototype(),
        ConfigObject::boxed_number(0.).prototype()
    );
    assert_ne!(boxed, ConfigObject::boxed_number(7.));
}

#[test]
fn typed_scalar_and_unit_entry_helpers_do_not_create_shadow_fields() {
    let header: Value = serde_json::from_str(CORPUS.lines().next().unwrap()).unwrap();
    for k in header["names"].as_array().unwrap() {
        let key = k.as_str().unwrap();
        let units = units(key);
        macro_rules! check {
            ($merge:path, $key:expr) => {{
                let k = $key;
                assert_eq!($merge(&[&[(k, Some(1))]], &[], |_, _, _| panic!()), Err(k));
                assert!(
                    $merge(&[&[(k, None)]], &[(k, Some(1))], |_, _, _| panic!())
                        .unwrap()
                        .is_empty()
                );
            }};
        }
        check!(codemirror_state::combine_config_entries, key);
        check!(codemirror_state::combine_config, key);
        check!(
            codemirror_state::utf16::combine_config_entries,
            units.as_slice()
        );
        check!(codemirror_state::utf16::combine_config, units.as_slice());
    }
}
