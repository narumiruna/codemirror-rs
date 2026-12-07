use codemirror_state::utf16::{
    ChangeSet, EditorState, Line, Text,
    numeric::{self, LineQueryError},
};
use serde_json::{Value, json};

fn describe(line: Result<Line, LineQueryError>) -> Value {
    match line {
        Ok(l) => json!([l.number, l.range.start, l.range.end, l.text.to_units()]),
        Err(LineQueryError::TypeError) => json!("TypeError"),
        Err(LineQueryError::RangeError) => json!("RangeError"),
    }
}

const PIN: &str = include_str!("fixtures/numeric_text.jsonl");

#[test]
fn line_queries_and_sliced_units_match_pin_on_native_documents() {
    for line in PIN.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let Some(lines) = row.get("lines") else {
            continue;
        };
        let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let sep: Vec<u16> = serde_json::from_value(row["sep"].clone()).unwrap();
        for q in row["queries"].as_array().unwrap() {
            let p = q["p"].as_str().unwrap().parse().unwrap();
            assert_eq!(
                describe(numeric::line_at(&text, p)),
                q["at"],
                "position {p}"
            );
            assert_eq!(describe(numeric::line(&text, p)), q["line"], "number {p}");
            assert_eq!(
                json!(numeric::slice_string(&text, p, None, &sep).unwrap()),
                q["tail"]
            );
            for pair in q["slices"].as_array().unwrap() {
                let end = pair[0].as_str().unwrap().parse().unwrap();
                assert_eq!(
                    json!(numeric::slice_string(&text, p, Some(end), &sep).unwrap()),
                    pair[1],
                    "range {p}..{end}"
                );
            }
        }
    }
}

#[test]
fn numeric_queries_do_not_relax_checked_state_or_change_lengths() {
    let row: Value = serde_json::from_str(PIN.lines().last().unwrap()).unwrap();
    // This pinned Text has one stored unit but reports half a unit of length.
    let part = numeric::Text::from_json(r#"["ab"]"#)
        .unwrap()
        .slice(0.5, Some(1.));
    assert_eq!(
        row["slice"],
        json!([
            part.length(),
            serde_json::from_str::<Value>(&part.to_json()).unwrap(),
            part.slice_string(0., None, &[10])
        ])
    );
    assert!(part.to_checked().is_err());
    for probe in row["wire"].as_array().unwrap() {
        let n = &probe[0];
        let selection = json!({"main":0,"ranges":[{"anchor":n,"head":n}]});
        let wire = json!({"doc":"ab","selection":selection}).to_string();
        let snapshot = numeric::StateSnapshot::from_json(&wire, &[], false);
        assert_eq!(
            snapshot
                .as_ref()
                .map(|s| json!(s.selection().main().unwrap().head()))
                .unwrap_or(json!("RangeError"))
                .to_string(),
            match probe[1].as_f64() {
                Some(n) => json!(n),
                None => probe[1].clone(),
            }
            .to_string()
        );
        let state = EditorState::from_json(&wire);
        let changes = ChangeSet::from_json(&json!([n]).to_string());
        let compatible = numeric::ChangeSet::from_json(&json!([n]).to_string()).unwrap();
        assert_eq!(
            probe[2],
            serde_json::from_str::<Value>(&compatible.to_json().unwrap()).unwrap()
        );
        if n.as_u64().is_none() {
            assert_eq!(probe[1], *n); // The pin retained this value, without clipping it.
            assert!(state.is_err());
            assert!(changes.is_err());
        } else {
            let head = state
                .map(|s| json!(s.selection().main().head()))
                .unwrap_or(json!("RangeError"));
            assert_eq!(head, probe[1]);
            assert_eq!(
                serde_json::from_str::<Value>(&changes.unwrap().to_json()).unwrap(),
                probe[2]
            );
        }
    }
}
