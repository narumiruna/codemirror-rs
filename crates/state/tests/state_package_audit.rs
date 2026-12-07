use codemirror_state::utf16::{
    ConfigObject as O, ConfigValue as V, combine_config_objects, numeric,
};
use serde_json::{Value, json};

#[test]
fn every_verified_runtime_export_has_a_scoped_audit_row() {
    let oracle: Value = serde_json::from_str(include_str!("fixtures/state_package.json")).unwrap();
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
    assert_eq!(oracle["name"], pin["name"]);
    assert_eq!(oracle["version"], pin["version"]);
    assert_eq!(oracle["integrity"], pin["verifiedIntegrity"]);
    assert_eq!(oracle["exports"], pin["modules"][0]["exports"]);
    let names: Vec<_> = include_str!("fixtures/state_package_audit.md")
        .lines()
        .filter_map(|line| {
            line.strip_prefix("| `")?
                .split_once("` |")
                .map(|(name, _)| name)
        })
        .collect();
    assert_eq!(json!(names), oracle["exports"]);
}

#[test]
fn numeric_wire_and_ordinary_rule_boundaries_are_explicit() {
    let oracle: Value = serde_json::from_str(include_str!("fixtures/state_package.json")).unwrap();
    let cases = &oracle["boundaries"];
    let z = codemirror_state::utf16::Text::from_units(&[122]).unwrap();
    let edit = numeric::ChangeSet::replace(2., 0.25, 0.25, z.into()).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&edit.to_json().unwrap()).unwrap(),
        cases["change"]
    );
    assert!(edit.to_checked().is_err());
    for (name, obj, method, a, b, upstream) in [
        (
            "numberFixed",
            O::boxed_number(3.5),
            "toFixed",
            1.,
            0.,
            "3.5",
        ),
        (
            "nonDecimal",
            O::boxed_number(0.5),
            "toString",
            2.,
            0.,
            "0.1",
        ),
        (
            "stringSlice",
            O::boxed_string(&[97, 98, 99]),
            "slice",
            1.,
            2.,
            "b",
        ),
    ] {
        assert_eq!(cases[name], upstream);
        let f = obj.get(method);
        let inputs = [a, b].map(|n| O::from_entries([("x", V::Number(n))]));
        assert_eq!(
            combine_config_objects(&inputs, &O::default(), &obj.with_hidden_field(&[120], f))
                .unwrap()
                .get("x"),
            V::from(cases[name].as_str().unwrap())
        );
    }
}
