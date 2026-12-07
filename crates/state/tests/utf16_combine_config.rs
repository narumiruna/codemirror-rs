use codemirror_state::utf16::{combine_config, combine_config_entries};
use serde_json::{Value, json};

fn entries(row: &Value) -> Vec<(Vec<u16>, Option<i64>)> {
    row.as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                serde_json::from_value(entry[0].clone()).unwrap(),
                entry[1].as_i64(),
            )
        })
        .collect()
}

fn as_slices(entries: &[(Vec<u16>, Option<i64>)]) -> Vec<(&[u16], Option<i64>)> {
    entries
        .iter()
        .map(|(name, value)| (name.as_slice(), *value))
        .collect()
}

#[test]
fn config_merge_uses_exact_utf16_names_in_defaults_values_callbacks_and_conflicts() {
    let mut rows = include_str!("fixtures/utf16_combine_config.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "@codemirror/state")
        .unwrap();
    assert_eq!(
        header["pin"],
        json!([pin["name"], pin["version"], pin["integrity"]])
    );
    for row in rows {
        let inputs = row["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(entries)
            .collect::<Vec<_>>();
        let defaults = entries(&row["defaults"]);
        let input_slices = inputs
            .iter()
            .map(|input| as_slices(input))
            .collect::<Vec<_>>();
        let groups = input_slices.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let defaults = as_slices(&defaults);
        let rules = row["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rule| {
                (
                    serde_json::from_value::<Vec<u16>>(rule[0].clone()).unwrap(),
                    rule[1].as_str().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        for ordered in [false, true] {
            let mut calls = Vec::new();
            let mut combine = |name: &[u16], a: &i64, b: &i64| {
                let (_, rule) = rules.iter().find(|(key, _)| key == name)?;
                calls.push(json!([name, a, b]));
                Some(match *rule {
                    "sum" => Some(a + b),
                    "reset" => None,
                    _ => unreachable!(),
                })
            };
            let result = if ordered {
                combine_config_entries(&groups, &defaults, &mut combine)
            } else {
                combine_config(&groups, &defaults, &mut combine)
                    .map(|map| map.into_iter().collect())
            };
            let result = match result {
                Ok(entries) => json!({"entries": entries.into_iter().map(|(name, value)| {
                value.map_or_else(|| json!([name]), |value| json!([name, value]))
            }).collect::<Vec<_>>()}),
                Err(name) => json!({"conflict": name}),
            };
            let expected = if ordered && row["ordered"].is_array() {
                json!({"entries": row["ordered"]})
            } else {
                row["result"].clone()
            };
            assert_eq!(result, expected, "{}", row["name"]);
            assert_eq!(json!(calls), row["calls"], "{}: calls", row["name"]);
        }
    }
}
