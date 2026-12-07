use codemirror_state::{
    AnnotationType, ConfigurationError,
    utf16::{self as unit, numeric as js},
};
use serde_json::{Value, json, value::RawValue};
use std::sync::{Arc, OnceLock};

const ROWS: &str = include_str!("fixtures/number_graph.jsonl");
fn num(n: f64) -> Value {
    if n.fract() == 0. {
        json!(n as i64)
    } else {
        json!(n)
    }
}
fn head(s: &js::StateContext<'_>) -> f64 {
    s.selection().main().unwrap().head()
}

#[test]
fn dependent_fields_providers_configuration_and_restore_use_number_state() {
    let row: Value = serde_json::from_str(ROWS.lines().next().unwrap()).unwrap();
    let sum = unit::Facet::new(|xs: &[&f64]| xs.iter().copied().sum::<f64>());
    let slot = unit::Compartment::new();
    let mark = AnnotationType::<f64>::new();
    let h = js::StateField::define(
        |s| Ok(head(s)),
        |_, tr| Ok(head(tr.state)),
        unit::StateFieldOptions::default()
            .compare(PartialEq::eq)
            .provide({
                let sum = sum.clone();
                move |r| sum.from_field(r, |x| x + 1.)
            }),
    );
    let derived = js::StateField::define(
        {
            let sum = sum.reader();
            move |s| Ok(*s.facet(&sum)?)
        },
        {
            let sum = sum.reader();
            let mark = mark.clone();
            move |old, tr| {
                Ok(old
                    + *tr.state.facet(&sum)?
                    + tr.annotations
                        .iter()
                        .find_map(|a| a.get(&mark))
                        .copied()
                        .unwrap_or(0.))
            }
        },
        Default::default(),
    );
    let r = derived.reader();
    let data = unit::language_data_provider_number(move |s, p, side| {
        vec![Arc::new(unit::LanguageData::default().with(
            "value",
            json!([p, side, num(*s.field(&r).unwrap().unwrap())]),
        ))]
    });
    let priority = unit::language_data_provider_number(|_, p, _| {
        vec![Arc::new(
            unit::LanguageData::default().with("value", json!(p)),
        )]
    })
    .with_precedence(codemirror_state::Precedence::High);
    let root = unit::Extension::group([
        (&derived).into(),
        slot.of(unit::Extension::group([sum.of(2.), (&h).into()])),
        data,
        priority,
    ]);
    let read = |s: &js::EditorState| {
        json!([
            num(head(&s.context())),
            num(s.snapshot().text().length()),
            s.field(&h.reader()).copied().map(num),
            num(*s.field(&derived.reader()).unwrap()),
            num(*s.facet(&sum).unwrap()),
            s.context()
                .language_data_at::<Value>("value", -0.25, 0.75)
                .unwrap()
        ])
    };
    let initial = js::EditorState::with_extensions(
        js::Text::from_json(r#"["ab"]"#).unwrap(),
        js::EditorSelection::single(0.25, 0.25),
        root.clone(),
    )
    .unwrap();
    let mut s = initial.clone();
    let mut states = vec![read(&s)];
    let empty = |s: &js::EditorState| {
        js::ChangeSet::replace(s.snapshot().text().length(), 0., 0., js::Text::default()).unwrap()
    };
    for i in 0..4 {
        let mut plan = js::TransactionPlan::new(if i == 0 {
            js::ChangeSet::replace(2., 0.25, 0.75, js::Text::from_json(r#"["Z"]"#).unwrap())
                .unwrap()
        } else {
            empty(&s)
        });
        match i {
            0 => plan.annotations.push(mark.of(3.)),
            2 => plan.effects.push(slot.reconfigure(sum.of(4.))),
            3 => {
                plan.selection = Some(js::EditorSelection::single(0.625, 0.625));
                plan.effects
                    .push(slot.reconfigure(unit::Extension::group([(&h).into(), sum.of(5.)])));
            }
            _ => {}
        }
        s = s.apply(&plan).unwrap();
        states.push(read(&s));
    }
    assert_eq!(json!(states), row["states"]);
    assert_eq!(read(&initial), row["retained"]);
    let codecs = [derived.json_optional_units(
        "derived".encode_utf16().collect::<Vec<_>>(),
        |v, s| {
            Ok(Some(
                RawValue::from_string(num(v + head(s)).to_string()).unwrap(),
            ))
        },
        |v, s| Ok(v.get().parse::<f64>().unwrap() - head(s)),
    )];
    let wire = s.to_json_with_fields(&codecs).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&wire).unwrap(), row["saved"]);
    assert_eq!(
        read(&js::EditorState::from_json_with_extensions(&wire, root, &codecs).unwrap()),
        row["restored"]
    );
    let rejected = |e: js::Error| match e {
        js::Error::RangeError => "RangeError",
        js::Error::Configuration(ConfigurationError::DependencyCycle) => "Error",
        _ => panic!("{e:?}"),
    };
    assert_eq!(
        rejected(
            s.update(&empty(&s), Some(&js::EditorSelection::single(99., 99.)))
                .unwrap_err()
        ),
        row["invalid"]
    );
    let mut duplicate = js::TransactionPlan::new(empty(&s));
    duplicate
        .effects
        .push(slot.of(unit::Extension::default()).append());
    assert_eq!(rejected(s.apply(&duplicate).unwrap_err()), row["duplicate"]);
    let reader = Arc::new(OnceLock::new());
    let cycle = js::StateField::define(
        {
            let reader = reader.clone();
            move |s| Ok(*s.field(reader.get().unwrap())?.unwrap())
        },
        |v: &i32, _| Ok(*v),
        Default::default(),
    );
    assert!(reader.set(cycle.reader()).is_ok());
    assert_eq!(
        rejected(
            js::EditorState::with_extensions(
                js::Text::default(),
                js::EditorSelection::single(0., 0.),
                (&cycle).into()
            )
            .unwrap_err()
        ),
        row["cycle"]
    );
    assert_eq!(read(&s), *states.last().unwrap());
}

#[test]
fn stock_rules_use_both_arguments_and_the_primitive_receiver() {
    use unit::{ConfigMergeError, ConfigObject as O, ConfigValue as V, combine_config_objects};
    for line in ROWS.lines().skip(1) {
        let r: Value = serde_json::from_str(line).unwrap();
        let method = r["method"].as_str().unwrap();
        let string = r["value"].is_array();
        let obj = if string {
            O::boxed_string(&serde_json::from_value::<Vec<u16>>(r["value"].clone()).unwrap())
        } else {
            O::boxed_number(r["value"].as_str().unwrap().parse().unwrap())
        };
        let f = obj.get(method);
        let a = V::Number(r["a"].as_f64().unwrap());
        let b = if string { V::Number(3.) } else { V::Null };
        let inputs = [a, b].map(|v| O::from_entries([("x", v)]));
        let actual =
            match combine_config_objects(&inputs, &O::default(), &obj.with_hidden_field(&[120], f))
            {
                Ok(o) => match o.get("x") {
                    V::String(units) if string => json!(units),
                    V::String(units) => json!(String::from_utf16(&units).unwrap()),
                    v => panic!("{v:?}"),
                },
                Err(ConfigMergeError::RangeError(_)) => json!("RangeError"),
                Err(e) => panic!("{e:?}"),
            };
        assert_eq!(actual, r["result"], "{line}");
    }
}
