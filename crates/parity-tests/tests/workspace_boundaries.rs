use std::{collections::BTreeSet, process::Command};

use serde_json::Value;

#[test]
fn workspace_keeps_lower_crates_independent() {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--offline",
            "--locked",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let packages = metadata["packages"].as_array().unwrap();
    let package = |name: &str| packages.iter().find(|pkg| pkg["name"] == name).unwrap();
    assert_eq!(packages.len(), 20);
    assert_eq!(
        package("codemirror-parity-tests")["publish"],
        serde_json::json!([])
    );
    let lower: &[(&str, &[&str])] = &[
        ("codemirror-state", &[]),
        ("perex", &[]),
        ("codemirror-stream-parser", &["perex"]),
        ("codemirror-syntax", &["codemirror-state"]),
        ("codemirror-history", &["codemirror-state"]),
        (
            "codemirror-view",
            &["codemirror-history", "codemirror-state"],
        ),
        ("codemirror-collab", &["codemirror-state"]),
        (
            "codemirror-language",
            &[
                "codemirror-state",
                "codemirror-stream-parser",
                "codemirror-syntax",
                "codemirror-view",
            ],
        ),
    ];
    for &(name, allowed) in lower {
        let dependencies: BTreeSet<_> = package(name)["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|dep| dep["path"].is_string())
            .map(|dep| dep["name"].as_str().unwrap())
            .collect();
        assert_eq!(dependencies, allowed.iter().copied().collect(), "{name}");
    }
}
