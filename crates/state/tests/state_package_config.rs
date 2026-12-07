use codemirror_state::utf16::{
    ConfigMergeError as Error, ConfigMergeHost, ConfigObject as Object, ConfigValue as V,
    OrdinaryConfigHost, combine_config_objects, combine_config_values,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/state_package.json")).unwrap()
}
fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn names(o: &Object) -> Vec<String> {
    OrdinaryConfigHost
        .own_keys(o)
        .unwrap()
        .iter()
        .map(|k| String::from_utf16(k).unwrap())
        .collect()
}
fn wire(v: &V) -> String {
    v.to_json().unwrap().unwrap()
}
fn result<T>(r: Result<T, Error>, ok: impl FnOnce(T) -> Value) -> Value {
    match r {
        Ok(v) => ok(v),
        Err(Error::Conflict(k)) => json!(format!(
            "Config merge conflict for field {}",
            String::from_utf16(&k).unwrap()
        )),
        Err(Error::TypeError(_) | Error::NotCallable(_)) => json!("TypeError"),
        Err(e) => panic!("{e:?}"),
    }
}
fn merge(a: V, b: V, rules: &Object) -> Result<V, Error> {
    combine_config_objects(
        &[
            Object::from_entries([("x", a)]),
            Object::from_entries([("x", b)]),
        ],
        &Object::default(),
        rules,
    )
    .map(|o| o.get("x"))
}
fn rule(f: V) -> Object {
    Object::from_entries([("x", f)])
}
fn next() -> V {
    Object::combiner(|_, _, b| b.clone())
}

#[test]
fn constructors_box_primitive_slots_and_string_unit_indices() {
    for (v, row) in [
        V::Bool(false),
        V::Bool(true),
        V::from(""),
        V::String(vec![65, 0xd83d, 0xde00, 0xd800]),
    ]
    .into_iter()
    .zip(fixture()["wrappers"].as_array().unwrap())
    {
        let rules = rule(Object::default().get("constructor"));
        let make = || match merge(v.clone(), V::Null, &rules).unwrap() {
            V::Object(o) => o,
            _ => panic!("wrapper"),
        };
        let o = make();
        let proto = o.prototype().unwrap();
        let V::Object(ctor) = o.get("constructor") else {
            panic!("constructor")
        };
        assert_eq!(ctor.get("prototype"), V::Object(proto.clone()));
        let entries: Vec<_> = o
            .entries()
            .map(|(k, v)| {
                let V::String(s) = v else { panic!() };
                json!([String::from_utf16(k).unwrap(), s])
            })
            .collect();
        let invoke = |r: &Object, f| {
            merge(
                V::Number(1.),
                V::Number(2.),
                &r.clone().with_hidden_field(&[120], f),
            )
        };
        let value_of = proto.get("valueOf");
        let bad = |r| {
            result(invoke(&r, value_of.clone()), |_| {
                panic!("receiver has no slot")
            })
        };
        let child = Object::default().with_prototype(Some(o.clone()));
        let writes: Vec<_> = ["0", "length", "valueOf"]
            .into_iter()
            .map(|k| {
                result(
                    combine_config_objects(
                        &[
                            Object::from_entries([("__proto__", V::Object(o.clone()))]),
                            Object::from_entries([(k, V::Number(7.))]),
                        ],
                        &Object::default(),
                        &Object::from_entries([("__proto__", next()), (k, next())]),
                    ),
                    |res| json!(res.has_own(k)),
                )
            })
            .collect();
        assert_eq!(
            json!({
                "wire":wire(&V::Object(o.clone())),"keys":names(&o),"entries":entries,"inherited":names(proto),"constructor":names(&ctor),
                "tag":String::from_utf16(match invoke(&o,Object::default().get("toString")).unwrap() {V::String(ref s)=>s,_=>panic!()}).unwrap(),
                "fresh":o != make(),"shared":Some(proto) == v.boxed().prototype(), "alias":proto.get("trimStart")==proto.get("trimLeft"),
                "protoSlot":wire(&invoke(proto,value_of.clone()).unwrap()),"value":wire(&invoke(&o,value_of.clone()).unwrap()),
                "string":wire(&invoke(&o,proto.get("toString")).unwrap()),"badReceiver":bad(Object::default()),"writes":writes,"inheritedSlot":bad(child),
            }),
            *row
        );
    }
}

#[test]
fn config_iteration_is_lazy_and_differs_from_string_index_enumeration() {
    let string = |s: &str| V::string_elements(&units(s)).collect::<Vec<_>>();
    let xy = || vec![V::from("x"), V::from("y")];
    let cases = [
        (
            vec![V::Bool(false), V::Number(0.), V::Bool(true)],
            V::from("a😀"),
            V::Undefined,
        ),
        (
            vec![
                V::String(vec![65, 0xd83d, 0xde00, 0xd800]),
                V::Bool(true),
                V::Number(7.),
            ],
            V::Null,
            V::Undefined,
        ),
        (string("😀😀"), V::from("BBB"), V::Undefined),
        (
            V::string_elements(&[0xd800, 0xd800]).collect(),
            V::Undefined,
            V::Undefined,
        ),
        (string("😀x"), V::Null, V::Undefined),
        (vec![V::Null], V::Null, V::Undefined),
        (vec![V::Undefined], V::Bool(true), V::Undefined),
        (xy(), V::Null, V::from("a")),
        (xy(), V::Null, V::Bool(false)),
        (xy(), V::Null, V::Null),
        (vec![V::from("x"); 2], V::Null, V::Null),
    ];
    let outputs: Vec<_> = cases
        .into_iter()
        .map(|(values, defaults, rules)| {
            result(combine_config_values(values, &defaults, &rules), |o| {
                json!(wire(&V::Object(o)))
            })
        })
        .collect();
    assert_eq!(json!(outputs), fixture()["inputs"]);
    let values = xy()
        .into_iter()
        .chain(std::iter::once_with(|| panic!("pulled after conflict")));
    assert_eq!(
        combine_config_values(values, &V::Undefined, &V::Undefined),
        Err(Error::Conflict(units("0")))
    );
}

#[test]
fn descriptor_lookup_does_not_invoke_the_getter() {
    let base = Object::default().with_getter(&units("own"), true, |this| this.get("label"));
    let child = Object::default().with_prototype(Some(base.clone()));
    let lookup = |o: &Object, k, setter| {
        merge(
            V::from(k),
            V::Number(7.),
            &o.clone().with_hidden_field(
                &[120],
                Object::default().get(if setter {
                    "__lookupSetter__"
                } else {
                    "__lookupGetter__"
                }),
            ),
        )
        .unwrap()
    };
    let getter = lookup(&child, "own", false);
    let pg = lookup(&child, "__proto__", false);
    let ps = lookup(&child, "__proto__", true);
    let invoke = |r| merge(V::Number(1.), V::Number(2.), &r).unwrap();
    let shadow = child.clone().with_hidden_field(&units("own"), V::Undefined);
    let v = invoke(rule(getter.clone()).with_hidden_field(&units("label"), V::from("child")));
    assert_eq!(
        json!([
            getter == lookup(&base, "own", false),
            lookup(&child, "own", true) == V::Undefined,
            String::from_utf16(match v {
                V::String(ref s) => s,
                _ => panic!(),
            })
            .unwrap(),
            lookup(&shadow, "own", false) == V::Undefined,
            pg == lookup(&base, "__proto__", false),
            ps != pg,
            invoke(child.with_hidden_field(&[120], pg)) == V::Object(base),
            invoke(rule(ps)) == V::Undefined
        ]),
        fixture()["accessors"]
    );
    let string = Object::boxed_string(&units("abc")).with_hidden_field(
        &units("toString"),
        Object::combiner(|_, _, _| V::String(vec![0xd800, 33])),
    );
    let boolean = Object::boxed_boolean(false).with_hidden_field(
        &units("valueOf"),
        Object::combiner(|_, _, _| panic!("Boolean JSON reads its slot")),
    );
    assert_eq!(
        json!([wire(&V::Object(string)), wire(&V::Object(boolean))]),
        fixture()["wrapperJSON"]
    );
}

#[test]
fn primitive_constructors_used_as_own_rules_convert_the_current_value() {
    let obj = Object::default().with_getter(&units("valueOf"), false, |_| {
        panic!("Boolean reads no properties")
    });
    let override_string = Object::boxed_string(&units("abc")).with_hidden_field(
        &units("toString"),
        Object::combiner(|_, _, _| V::from("override")),
    );
    let string = Object::boxed_string(&[]).get("constructor");
    let boolean = Object::boxed_boolean(false).get("constructor");
    let results: Vec<Value> = [
        (V::Bool(false), string.clone()),
        (V::Number(-0.), boolean.clone()),
        (V::Object(obj), boolean),
        (V::Object(override_string), string),
    ]
    .into_iter()
    .map(|(v, f)| {
        let s = wire(&merge(v, V::Null, &rule(f)).unwrap());
        serde_json::from_str(&s).unwrap()
    })
    .collect();
    assert_eq!(json!(results), fixture()["constructors"]);
}

#[test]
fn a_getter_cannot_install_a_cyclic_result_prototype() {
    let seen = Arc::new(Mutex::new(None));
    let inherited = Object::default().with_getter(&units("observed"), true, {
        let seen = seen.clone();
        move |receiver| {
            *seen.lock().unwrap() = Some(receiver.clone());
            V::Number(1.)
        }
    });
    let input = Object::from_entries([("observed", V::Number(1.))]).with_getter(
        &units("__proto__"),
        true,
        move |_| V::Object(Object::default().with_prototype(seen.lock().unwrap().take())),
    );
    let r = combine_config_objects(
        &[
            Object::from_entries([("__proto__", V::Object(inherited))]),
            input,
        ],
        &Object::default(),
        &Object::from_entries([("__proto__", next())]),
    );
    assert_eq!(r, Err(Error::TypeError(units("__proto__"))));
    assert_eq!(fixture()["cycle"], "TypeError");
}

#[test]
fn retained_receiver_observes_later_assignments() {
    let seen = Arc::new(Mutex::new(None));
    let inherited = Object::default().with_getter(&units("observed"), true, {
        let seen = seen.clone();
        move |s| {
            *seen.lock().unwrap() = Some(s.clone());
            V::Number(1.)
        }
    });
    let result = combine_config_objects(
        &[
            Object::from_entries([("__proto__", V::Object(inherited))]),
            Object::from_entries([("observed", V::Number(1.)), ("later", V::Number(7.))]),
        ],
        &Object::default(),
        &Object::from_entries([("__proto__", next())]),
    )
    .unwrap();
    let saved = seen.lock().unwrap().take().unwrap();
    assert_eq!(
        json!([
            saved == result,
            wire(&saved.get("later")).parse::<i64>().unwrap()
        ]),
        fixture()["boundaries"]["liveReceiver"]
    );
}

type Events = Arc<Mutex<Vec<String>>>;
fn getter(events: &Events, name: &str) -> impl Fn(&Object) -> V + Send + Sync + 'static {
    let (events, name) = (events.clone(), name.to_owned());
    move |r| {
        let V::String(id) = r.get("id") else {
            panic!("missing receiver id")
        };
        events
            .lock()
            .unwrap()
            .push(format!("{name}:{}", String::from_utf16(&id).unwrap()));
        V::String(id)
    }
}
#[test]
fn own_getters_and_inherited_defaults_use_the_actual_receiver() {
    for (mode, row) in ["keep", "write", "inheritedRule"]
        .into_iter()
        .zip(fixture()["getters"].as_array().unwrap())
    {
        let events = Events::default();
        let input = Object::default()
            .with_getter(&units("id"), true, {
                let events = events.clone();
                move |_| {
                    events.lock().unwrap().push("id".into());
                    V::from("result")
                }
            })
            .with_getter(&units("constructor"), true, {
                let events = events.clone();
                move |_| {
                    events.lock().unwrap().push("constructor".into());
                    V::Number(1.)
                }
            })
            .with_prototype(Some(Object::default().with_getter(
                &units("never"),
                true,
                |_| panic!("inherited input getter"),
            )));
        let parent =
            Object::default().with_getter(&units("mirror"), true, getter(&events, "mirror"));
        let defaults = Object::default()
            .with_prototype(Some(
                Object::default()
                    .with_getter(&units("last"), true, getter(&events, "last"))
                    .with_getter(&units("hidden"), true, |_| panic!("shadowed default")),
            ))
            .with_hidden_field(&units("id"), V::from("defaults"))
            .with_hidden_field(&units("hidden"), V::Number(0.))
            .with_getter(&units("mirror"), true, |_| panic!("default not needed"));
        let table =
            Object::default()
                .with_prototype(None)
                .with_getter(&units("constructor"), false, {
                    let read = getter(&events, "rule");
                    let call = Object::combiner({
                        let event = getter(&events, "call");
                        move |r, _, b| {
                            event(r);
                            b.clone()
                        }
                    });
                    move |r| {
                        read(r);
                        call.clone()
                    }
                });
        let rules = if mode == "inheritedRule" {
            Object::default().with_prototype(Some(table))
        } else {
            table
        };
        let rules = rules
            .with_hidden_field(&units("id"), V::from("rules"))
            .with_hidden_field(&units("mirror"), next())
            .with_hidden_field(&units("__proto__"), next());
        let mut inputs = vec![
            Object::from_entries([("__proto__", V::Object(parent))]),
            input,
        ];
        if mode == "write" {
            inputs.push(Object::from_entries([("mirror", V::Number(99.))]));
        }
        let output = result(combine_config_objects(&inputs, &defaults, &rules), |o| {
            json!(wire(&V::Object(o)))
        });
        assert_eq!(json!([*events.lock().unwrap(), output]), *row, "{mode}");
    }
}
