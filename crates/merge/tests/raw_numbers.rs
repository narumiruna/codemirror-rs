use std::{cell::RefCell, sync::Arc};

use codemirror_merge::stock::numeric::{
    Change, Chunk, ChunkArray, DiffOptions, Error, diff, presentable_diff,
};
use codemirror_state::utf16::{
    self,
    numeric::{ChangeDesc, LineQueryError, Text},
};
use serde_json::{Value, json};

fn number(v: &Value) -> f64 {
    match v.as_str() {
        Some("NaN") => f64::NAN,
        Some("-Infinity") => f64::NEG_INFINITY,
        Some("Infinity") => f64::INFINITY,
        Some("-0") => -0.,
        _ => v.as_f64().unwrap(),
    }
}
fn tag(n: f64) -> Value {
    if n.to_bits() == (-0f64).to_bits() {
        json!("-0")
    } else if n.is_nan() {
        json!("NaN")
    } else if n.is_infinite() {
        json!(if n.is_sign_negative() {
            "-Infinity"
        } else {
            "Infinity"
        })
    } else {
        json!(n)
    }
}
fn bounds(v: &Value) -> [f64; 4] {
    v.as_array()
        .unwrap()
        .iter()
        .map(number)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}
fn change(v: &Value) -> Change {
    let [a, b, c, d] = bounds(v);
    Change::new(a, b, c, d)
}
fn record(c: &Change) -> Value {
    json!([c.from_a, c.to_a, c.from_b, c.to_b].map(tag))
}
fn records(changes: &[Change]) -> Value {
    Value::Array(changes.iter().map(record).collect())
}
fn pack(c: &Chunk) -> Value {
    let bounds = [c.from_a, c.to_a, c.from_b, c.to_b].map(tag);
    json!([
        bounds,
        tag(c.end_a()),
        tag(c.end_b()),
        c.precise,
        records(&c.changes)
    ])
}
fn offset(row: &Value) -> Value {
    let c = change(&row["coords"]);
    let chunk = Arc::new(Chunk::new(
        Arc::new([c]),
        c.from_a,
        c.to_a,
        c.from_b,
        c.to_b,
    ));
    let a = number(&row["offsets"][0]);
    let b = row["offsets"].get(1).map(number);
    let shifted = chunk.offset(a, b.unwrap_or(a));
    json!([
        record(&c),
        record(&c.offset(a, b)),
        pack(&chunk),
        pack(&shifted),
        Arc::ptr_eq(&chunk, &shifted),
        Arc::ptr_eq(&chunk.changes, &shifted.changes)
    ])
}
fn run(row: &Value, log: &RefCell<Vec<Value>>) -> Result<Value, Error> {
    let [a, b] = ["a", "b"].map(|key| {
        row[key]
            .as_str()
            .unwrap()
            .repeat(row["repeat"].as_u64().unwrap_or(1) as usize)
            .encode_utf16()
            .collect::<Vec<_>>()
    });
    let callback = |a: &[u16], b: &[u16]| {
        let sample = |s: &[u16]| {
            json!([
                s.len(),
                String::from_utf16(&s[..s.len().min(4)]).unwrap(),
                String::from_utf16(&s[s.len().saturating_sub(4)..]).unwrap()
            ])
        };
        log.borrow_mut().push(json!([sample(a), sample(b)]));
        row["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(change)
            .collect()
    };
    let options = DiffOptions {
        diff_override: row["changes"].is_array().then_some(&callback),
        ..Default::default()
    };
    let op = row["op"].as_str().unwrap();
    match op {
        "diff" => return Ok(records(&diff(&a, &b, &options))),
        "present" => return Ok(records(&presentable_diff(&a, &b, &options)?)),
        _ => (),
    }
    let [a, b] = [a, b].map(|s| Text::from(utf16::Text::from_units(&s).unwrap()));
    if op == "build" {
        return Ok(Value::Array(
            Chunk::build(&a, &b, &options)?
                .iter()
                .map(|c| pack(c))
                .collect(),
        ));
    }
    let old: ChunkArray = row["old"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            let [p, q, r, s] = bounds(v);
            Arc::new(Chunk {
                precise: false,
                ..Chunk::new(
                    Arc::new([Change::new(-0., f64::NAN, f64::NEG_INFINITY, 0.25)]),
                    p,
                    q,
                    r,
                    s,
                )
            })
        })
        .collect();
    let desc = ChangeDesc::from_sections(
        row["desc"]
            .as_array()
            .unwrap()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|s| [number(&s[0]), number(&s[1])])
            .collect(),
    );
    let update = match op {
        "updateA" => Chunk::update_a,
        "updateB" => Chunk::update_b,
        _ => panic!("{op}"),
    };
    let next = update(&old, &a, &b, &desc, &options)?;
    let rows: Vec<_> = next
        .iter()
        .map(|c| {
            let idx = old
                .iter()
                .position(|p| Arc::ptr_eq(p, c))
                .map_or(-1, |i| i as isize);
            let changes = old
                .iter()
                .position(|p| Arc::ptr_eq(&p.changes, &c.changes))
                .map_or(-1, |i| i as isize);
            json!([pack(c), idx, changes])
        })
        .collect();
    Ok(json!([Arc::ptr_eq(&old, &next), rows]))
}

// JSON numbers in the oracle are binary64, regardless of decimal spelling.
fn normalize(v: &mut Value) {
    if let Some(n) = v.as_f64() {
        *v = json!(n);
    } else if let Some(a) = v.as_array_mut() {
        a.iter_mut().for_each(normalize);
    }
}

#[test]
fn number_coordinates_match_pinned_calls_and_identity() {
    for line in include_str!("fixtures/raw_numbers.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mut actual = if row["op"] == "offset" {
            offset(&row)
        } else {
            let calls = RefCell::default();
            let result = run(&row, &calls).unwrap_or_else(|err| match err {
                Error::Line(LineQueryError::TypeError) => json!("TypeError"),
                Error::Line(LineQueryError::RangeError) => json!("RangeError"),
                Error::NonTerminatingScan => json!("ScanTimeout"),
            });
            assert_eq!(json!(calls.into_inner()), row["calls"], "{line}");
            result
        };
        let mut expected = row["result"].clone();
        normalize(&mut actual);
        normalize(&mut expected);
        assert_eq!(actual, expected, "{line}");
    }
}
