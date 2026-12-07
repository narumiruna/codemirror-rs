use codemirror_state::{
    MapMode,
    utf16::{
        self as unit,
        numeric::{self as js, ChangeSet, EditorSelection, Error, StateSnapshot, Text},
    },
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> + '_ {
    include_str!("fixtures/number_geometry.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .filter(move |r| r["kind"] == kind)
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap()
}
fn label(n: f64) -> String {
    if n == f64::INFINITY {
        "Infinity".into()
    } else if n == f64::NEG_INFINITY {
        "-Infinity".into()
    } else {
        n.to_string()
    }
}
fn quote(units: Vec<u16>) -> String {
    let mut s = String::new();
    unit::write_json_string(&mut s, units).unwrap();
    s
}
fn attempt<T>(result: Result<T, impl Into<Error>>, f: impl FnOnce(T) -> Value) -> Value {
    result
        .map(f)
        .unwrap_or_else(|e| json!(e.into().to_string()))
}
fn line(l: Result<js::Line, js::LineQueryError>) -> Value {
    attempt(l, |l| {
        json!([l.number, label(l.from), label(l.to), quote(l.text)])
    })
}
fn tree(t: &Text) -> Value {
    json!([
        label(t.length()),
        t.line_count(),
        t.children().map(|c| c.iter().map(tree).collect::<Vec<_>>())
    ])
}
fn describe(t: &Text) -> Value {
    let lookup = [0., 0.5, t.length(), t.length() + 0.25, f64::NAN]
        .map(|p| json!([label(p), line(t.line_at(p))]));
    let by_line =
        [1., 1.25, 32.5, t.line_count() as f64].map(|p| json!([label(p), line(t.line(p))]));
    json!({"tree":tree(t),"wire":t.to_json(),"string":quote(t.slice_string(0.,None,&[0xd800,124])),"lookup":lookup,"byLine":by_line})
}

#[test]
fn slices_keep_reported_lengths_through_leaf_and_branch_operations() {
    let other = Text::from_json(r#"["!","b"]"#).unwrap();
    for r in rows("text") {
        let d = Text::from_json(field(&r, "doc")).unwrap();
        let a = field(&r, "a").parse().unwrap();
        let b = field(&r, "b").parse().unwrap();
        let s = d.slice(a, Some(b));
        assert_eq!(describe(&s), r["slice"], "{a}..{b}");
        assert_eq!(describe(&s.slice(0.25, Some(1.25))), r["again"]);
        assert_eq!(attempt(s.append(&other), |s| describe(&s)), r["append"]);
        assert_eq!(attempt(d.replace(a, b, &s), |s| describe(&s)), r["replace"]);
        if let Ok(checked) = s.to_checked() {
            assert_eq!(checked.len() as f64, s.length());
            assert_eq!(checked.to_lines(), s.to_lines());
        }
    }
}
#[test]
fn state_restoration_checks_all_ranges_and_only_reads_main_when_needed() {
    let changes = ChangeSet::from_json(r#"[1.5,[1,"XY"],2.5]"#).unwrap();
    for r in rows("selection") {
        let input = field(&r, "input");
        let obj: Value = serde_json::from_str(input).unwrap();
        let selection = EditorSelection::from_json(&obj["selection"].to_string());
        assert_eq!(
            attempt(
                selection,
                |s| json!({"wire":s.to_json().unwrap(),"main":s.main().map(|r|r.to_json())})
            ),
            r["selection"]
        );
        for (i, multiple) in [false, true].into_iter().enumerate() {
            let state = StateSnapshot::from_json(input, &[], multiple);
            let observed = state.and_then(|s| {
                let wire = s.to_json()?;
                let end = s.apply(&changes).and_then(|s| s.to_json());
                Ok(json!([wire, attempt(end, |s| json!(s))]))
            });
            assert_eq!(attempt(observed, |v| v), r["states"][i]);
        }
    }
}
#[test]
fn numeric_sections_use_binary64_for_lookup_and_distinguish_deletion_from_errors() {
    for r in rows("desc") {
        let d = js::ChangeDesc::from_json(field(&r, "wire"));
        let expected = &r["result"];
        if let Ok(d) = d {
            assert_eq!(d.to_json(), expected["wire"]);
            assert_eq!(label(d.length()), expected["length"]);
            assert_eq!(label(d.new_length()), expected["newLength"]);
            assert_eq!(d.inverted().to_json(), expected["inverse"]);
            assert_eq!(
                json!(
                    d.gaps()
                        .map(|(a, b, n)| [a, b, n].map(label))
                        .collect::<Vec<_>>()
                ),
                expected["gaps"]
            );
            assert_eq!(
                json!(
                    [(-1., 0.), (0.5, 0.75), (1., 1.), (f64::NAN, 2.)].map(|(a, b)| {
                        match d.touches_range(a, b) {
                            codemirror_state::RangeTouch::None => json!(false),
                            codemirror_state::RangeTouch::Touch => json!(true),
                            codemirror_state::RangeTouch::Cover => json!("cover"),
                        }
                    })
                ),
                expected["touch"]
            );
            for m in expected["maps"].as_array().unwrap() {
                let p = m[0].as_str().unwrap().parse().unwrap();
                let assoc = m[1].as_f64().unwrap();
                let mode = [
                    MapMode::Simple,
                    MapMode::TrackDel,
                    MapMode::TrackBefore,
                    MapMode::TrackAfter,
                ][m[2].as_u64().unwrap() as usize];
                assert_eq!(
                    attempt(d.map_pos(p, assoc, mode), |p| json!(p.map(label))),
                    m[3]
                );
            }
        } else {
            assert_eq!(d.unwrap_err().to_string(), *expected);
        }
    }
}
#[test]
fn numeric_wire_edits_apply_to_real_unit_text_and_check_document_lengths() {
    let base = unit::Text::from_units(&"a😀bc".encode_utf16().collect::<Vec<_>>()).unwrap();
    let d = Text::from(base.clone());
    for r in rows("changes") {
        let c = ChangeSet::from_json(field(&r, "wire"));
        assert_eq!(
            attempt(c, |c| {
                let result = c.apply(&d);
                if let Ok(checked) = c.to_checked() {
                    assert_eq!(checked.to_json(), c.to_json().unwrap());
                    if let Ok(end) = checked.apply(&base) {
                        assert_eq!(end.to_json(), result.as_ref().unwrap().to_json());
                    }
                }
                let groups = [false, true].map(|individual| {
                    let ranges: Vec<_> = c.desc().changed_ranges(individual).collect();
                    let actual = c
                        .iter_changes(individual)
                        .map(|change| {
                            let (a, b, t) = change.unwrap();
                            (
                                (a.clone(), b.clone()),
                                json!([
                                    ([a.start, a.end, b.start, b.end].map(label)),
                                    label(t.length()),
                                    t.to_json()
                                ]),
                            )
                        })
                        .collect::<Vec<_>>();
                    assert!(actual.iter().map(|(r, _)| r).eq(&ranges));
                    actual.into_iter().map(|(_, v)| v).collect::<Vec<_>>()
                });
                json!({"wire":c.to_json().unwrap(),"desc":c.desc().to_json(),"inverse":c.invert(&Text::from_json(r#"["ab"]"#).unwrap()).to_json().unwrap(),"groups":groups,"apply":attempt(result,|t|describe(&t))})
            }),
            r["result"]
        );
    }
}
#[test]
fn edit_with_fractional_insert_keeps_geometry_separate_from_wire_content() {
    let r = rows("edit").next().unwrap();
    let d = Text::from_json(r#"["abc"]"#).unwrap();
    let ins = d.slice(0.5, Some(1.));
    let changes = ChangeSet::replace(d.length(), 1.25, 2., ins).unwrap();
    assert!(changes.to_checked().is_err());
    let state = StateSnapshot::new(d, EditorSelection::single(1.25, 1.25), &[], false).unwrap();
    let end = state.apply(&changes).unwrap();
    assert_eq!(changes.to_json().unwrap(), r["change"]);
    assert_eq!(changes.desc().to_json(), r["desc"]);
    assert_eq!(describe(end.text()), r["doc"]);
    assert_eq!(end.to_json().unwrap(), r["state"]);
    assert!(end.to_checked().is_err());
    assert_ne!(
        ChangeSet::from_json(&changes.to_json().unwrap())
            .unwrap()
            .desc()
            .new_length(),
        changes.desc().new_length()
    );
}

#[test]
fn numeric_composition_and_rebasing_keep_section_and_insert_geometry() {
    let base = Text::from_json(r#"["abcdef"]"#).unwrap();
    let ins = base.slice(0.5, Some(1.));
    let describe = |c: ChangeSet| {
        json!([
            c.to_json().unwrap(),
            c.desc().to_json(),
            c.apply(&base).unwrap().to_json()
        ])
    };
    for r in rows("transform") {
        let a = ChangeSet::from_json(field(&r, "a")).unwrap();
        let b = ChangeSet::from_json(field(&r, "b")).unwrap();
        let length = a.desc().new_length();
        let follow = ChangeSet::replace(length, length / 4., length / 2., ins.clone()).unwrap();
        assert_eq!(describe(a.compose(&follow).unwrap()), r["compose"]);
        assert_eq!(
            a.desc().compose(follow.desc()).unwrap().to_json(),
            r["compose"][1]
        );
        for (i, before) in [false, true].into_iter().enumerate() {
            let expected = &r["rebase"][i];
            let mapped = a.map(&b, before).unwrap();
            assert_eq!(mapped.to_json().unwrap(), expected[0]);
            assert_eq!(
                a.map_desc(b.desc(), before).unwrap().to_json().unwrap(),
                expected[1]
            );
            assert_eq!(
                a.desc().map(b.desc(), before).unwrap().to_json(),
                expected[2]
            );
            assert_eq!(describe(b.compose(&mapped).unwrap()), expected[3]);
        }
    }
    let d = js::ChangeDesc::from_sections(vec![[1., 1.]]);
    let wrong = js::ChangeDesc::from_sections(vec![[2., 2.]]);
    assert_eq!(
        d.compose(&wrong).unwrap_err(),
        js::TransformError::MismatchedLength
    );
    assert_eq!(
        wrong.map(&d, false).unwrap_err(),
        js::TransformError::MismatchedLength
    );
    let invalid = js::ChangeDesc::from_sections(vec![[-1., 0.]]);
    assert_eq!(
        invalid.map(&d, true).unwrap_err(),
        js::TransformError::InvalidGeometry
    );
}

#[test]
fn inverse_with_a_missing_payload_fails_on_serialization() {
    let row = rows("nanInverse").next().unwrap();
    let t = Text::from_json(r#"["abc"]"#).unwrap();
    let changes = ChangeSet::replace(t.length(), 0., 0., t.slice(f64::NAN, None)).unwrap();
    assert_eq!(changes.to_json().unwrap(), row["original"]);
    assert_eq!(
        changes.invert(&t).to_json().unwrap_err().to_string(),
        row["inverse"]
    );
}

#[test]
fn cursor_skips_and_text_equality_distinguish_line_content_from_reported_length() {
    fn trace(mut advance: impl FnMut(f64) -> js::Chunk) -> Value {
        json!(
            [0., 0.5, -0.25, 2.5, 0., 1000., -2., 0., f64::NAN].map(|skip| {
                let c = advance(skip);
                json!([quote(c.value), c.done, c.line_break])
            })
        )
    }
    for row in rows("cursor") {
        let d = Text::from_json(field(&row, "doc")).unwrap();
        let t = d.slice(0.5, Some(d.length() - 0.75));
        let results: Vec<_> = [unit::Direction::Forward, unit::Direction::Reverse]
            .map(|dir| {
                let mut c = t.iter(dir);
                trace(|s| c.advance(s))
            })
            .into_iter()
            .chain(
                [(0.25, t.length() - 0.5), (t.length() - 0.25, -1.)].map(|(a, b)| {
                    let mut c = t.iter_range(a, Some(b));
                    trace(|s| c.advance(s))
                }),
            )
            .chain([(None, None), (Some(1.25), Some(3.5))].map(|(a, b)| {
                let mut c = t.iter_lines(a, b).unwrap();
                trace(|s| c.advance(s))
            }))
            .collect();
        assert_eq!(json!(results), row["cursors"]);
        assert_eq!(
            json!(
                [
                    t.clone(),
                    t.slice(0., None),
                    Text::from_json(&t.to_json()).unwrap(),
                    t.append(&Text::from_json(r#"["!"]"#).unwrap()).unwrap()
                ]
                .map(|v| t.equals(&v))
            ),
            row["equals"]
        );
    }
}

#[test]
fn range_metadata_and_crossed_endpoints_survive_mapping_and_checked_conversion() {
    let desc = js::ChangeDesc::from_json("[1,-1,4,3]").unwrap();
    let checked = desc.to_checked().unwrap();
    let shape = |r: js::SelectionRange| {
        json!([
            label(r.from),
            label(r.to),
            label(r.anchor()),
            label(r.head()),
            match r.assoc() {
                Some(codemirror_state::Assoc::Before) => -1,
                Some(codemirror_state::Assoc::After) => 1,
                None => 0,
            },
            r.bidi_level(),
            r.undirectional(),
            r.goal_column
        ])
    };
    for row in rows("range") {
        let a = field(&row, "anchor").parse().unwrap();
        let h = field(&row, "head").parse().unwrap();
        let r = js::SelectionRange::range(
            a,
            h,
            Some(1.25),
            row["bidi"].as_f64(),
            row["assoc"].as_f64().unwrap(),
        );
        let c = js::SelectionRange::cursor(1.5, -1., Some(5.), Some(0.25));
        let mapped = r.map(&desc, -1.).unwrap();
        assert_eq!(shape(r), row["range"]);
        assert_eq!(shape(mapped), row["mapped"]);
        assert_eq!(shape(r.extend(0.75, 2.25, 0.)), row["extend"]);
        assert_eq!(
            json!([
                r.equals(mapped, false),
                r.equals(js::SelectionRange::range(a, h, Some(1.25), None, 0.), false),
                r.equals(c, true)
            ]),
            row["eq"]
        );
        if let Ok(normal) = r.to_checked() {
            assert_eq!(
                normal
                    .map(&checked, codemirror_state::Assoc::Before)
                    .unwrap(),
                mapped.to_checked().unwrap()
            );
            assert!(r.equals(normal.into(), true));
        }
        let s = EditorSelection::create(vec![r, c], 0.).unwrap();
        assert_eq!(s.to_json().unwrap(), row["selection"]);
        assert_eq!(
            s.add_range(mapped, true).unwrap().to_json().unwrap(),
            row["add"]
        );
        assert_eq!(
            json!([0., 0.5, 1., 3.].map(|p| attempt(
                s.replace_range(c, Some(p)).and_then(|s| s.to_json()),
                |v| json!(v)
            ))),
            row["replace"]
        );
    }
}
#[test]
fn wrappers_keep_identity_slots_inheritance_and_json_semantics_in_subsequent_merges() {
    use unit::{
        ConfigMergeError, ConfigMergeHost, ConfigObject as O, ConfigValue as V, OrdinaryConfigHost,
        combine_config_objects as combine,
    };
    let empty = O::default();
    let own_keys = |obj: &O| {
        OrdinaryConfigHost
            .own_keys(obj)
            .unwrap()
            .into_iter()
            .map(|k| String::from_utf16(&k).unwrap())
            .collect::<Vec<_>>()
    };
    let run = |rules: &O, a: V, b: V| {
        combine(
            &[O::from_entries([("x", a)]), O::from_entries([("x", b)])],
            &empty,
            rules,
        )
        .map(|r| r.get("x"))
    };
    let rules = O::from_entries([("x", empty.get("constructor"))]);
    for row in rows("box") {
        let n = field(&row, "n").parse().unwrap();
        let make = || run(&rules, V::Number(n), V::Number(99.)).unwrap();
        let V::Object(obj) = make() else { panic!() };
        let V::Object(second) = make() else { panic!() };
        assert_eq!(
            obj.number_value().unwrap().to_bits(),
            field(&row, "value").parse::<f64>().unwrap().to_bits()
        );
        assert_eq!(json!(own_keys(&obj)), row["own"]);
        assert_eq!(json!(obj != second), row["fresh"]);
        assert_eq!(json!(obj.prototype() == second.prototype()), row["shared"]);
        let v = V::Object(obj.clone());
        assert_eq!(
            json!(run(&rules, v.clone(), V::Number(99.)).unwrap() == v),
            row["kept"]
        );
        assert_eq!(
            V::Object(O::from_entries([("x", v.clone())]))
                .to_json()
                .unwrap()
                .unwrap(),
            row["wire"]
        );
        let proto = obj.prototype().unwrap();
        let V::Object(cons) = obj.get("constructor") else {
            panic!()
        };
        assert_eq!(cons.get("prototype"), V::Object(proto.clone()));
        assert_eq!(json!(own_keys(proto)), row["numberProto"]);
        assert_eq!(json!(own_keys(&cons)), row["constructorKeys"]);
        let rule = |obj: O, f| obj.with_hidden_field(&[120], f);
        assert_eq!(
            run(
                &rule(obj.clone(), empty.get("toString")),
                V::Number(1.),
                V::Number(2.)
            )
            .unwrap(),
            V::from(field(&row, "tag"))
        );
        let obj_key = O::from_entries([
            ("x", empty.get("hasOwnProperty")),
            (field(&row, "keyName"), V::Null),
        ]);
        assert_eq!(
            run(&obj_key, v, V::Number(2.)).unwrap(),
            V::Bool(row["key"].as_bool().unwrap())
        );
        let bad = run(
            &rule(empty.clone(), proto.get("valueOf")),
            V::Number(1.),
            V::Number(2.),
        )
        .unwrap_err();
        assert_eq!(bad, ConfigMergeError::TypeError(vec![120]));
        assert_eq!(row["badReceiver"], "TypeError");
        let inherited = O::default().with_prototype(Some(obj));
        assert!(inherited.number_value().is_none());
    }
    let r = rows("conversion").next().unwrap();
    let wrapper = O::boxed_number(-31.);
    let convert = |a| {
        run(
            &O::from_entries([("x", wrapper.get("constructor"))]),
            a,
            V::Number(123.),
        )
    };
    for pair in r["strings"].as_array().unwrap() {
        assert_eq!(
            convert(V::from(pair[0].as_str().unwrap()))
                .unwrap()
                .to_json()
                .unwrap()
                .unwrap(),
            pair[1]
        );
    }
    assert_eq!(
        convert(V::Object(O::from_entries([(
            "valueOf",
            wrapper.get("constructor")
        )])))
        .unwrap()
        .to_json()
        .unwrap()
        .unwrap(),
        r["noArgs"]
    );
    assert_eq!(
        convert(V::Object(O::default().with_prototype(None))),
        Err(ConfigMergeError::TypeError(vec![120]))
    );
    assert_eq!(r["noPrimitive"], "TypeError");
    let next = O::combiner(|_, _, b| b.clone());
    let init = O::from_entries([("__proto__", wrapper.get("constructor"))]);
    let set = O::from_entries([("MAX_VALUE", V::Number(1.))]);
    let rules = O::from_entries([("__proto__", next.clone()), ("MAX_VALUE", next)]);
    assert_eq!(
        combine(&[init, set], &empty, &rules),
        Err(ConfigMergeError::TypeError(
            "MAX_VALUE".encode_utf16().collect()
        ))
    );
    assert_eq!(r["readonly"], "TypeError");
    let receiver = wrapper
        .clone()
        .with_hidden_field(&[120], wrapper.get("toString"));
    for pair in r["radices"].as_array().unwrap() {
        match run(
            &receiver,
            V::Number(pair[0].as_f64().unwrap()),
            V::Bool(false),
        ) {
            Ok(V::String(s)) => assert_eq!(String::from_utf16(&s).unwrap(), pair[1]),
            Err(ConfigMergeError::RangeError(key)) => {
                assert_eq!(key, [120]);
                assert_eq!(pair[1], "RangeError");
            }
            other => panic!("{other:?}"),
        }
    }
    let replace = |k: &str, f| {
        V::Object(
            wrapper
                .clone()
                .with_hidden_field(&k.encode_utf16().collect::<Vec<_>>(), f),
        )
    };
    assert_eq!(
        replace("valueOf", O::combiner(|_, _, _| V::from("0x10")))
            .to_json()
            .unwrap()
            .unwrap(),
        r["override"]
    );
    let payload = replace("toJSON", O::combiner(|_, k, _| k.clone()));
    assert_eq!(
        V::Object(O::from_entries([("payload", payload)]))
            .to_json()
            .unwrap()
            .unwrap(),
        r["toJSON"]
    );
}
