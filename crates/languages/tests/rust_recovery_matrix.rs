use codemirror_languages::{language::lezer::ParseError, language_data::rust_language};

fn replay(
    doc: &[u16],
    error: Option<usize>,
    count: usize,
    named: u32,
    packed: u32,
) -> Result<(), String> {
    let base = rust_language();
    let out = base.parse_utf16(doc).map_err(|e| format!("{e:?}"))?;
    let mut nodes = vec![out.root()];
    let (mut n, mut name, mut h) = (0, 2166136261u32, 2166136261u32);
    while let Some(node) = nodes.pop() {
        for x in [
            u32::from(node.term()),
            node.range().start as u32,
            node.range().end as u32,
        ] {
            name = (name ^ x).wrapping_mul(16777619);
            h = (h ^ x).wrapping_mul(16777619);
        }
        h = (h ^ u32::from(node.is_packed())).wrapping_mul(16777619);
        n += 1;
        nodes.extend(node.children().rev());
    }
    let err = match base.configure(Some(true), None).parse_utf16(doc) {
        Ok(_) => None,
        Err(ParseError::UnexpectedToken { offset, .. }) => Some(offset),
        Err(e) => return Err(format!("strict {e:?}")),
    };
    if (err, n, name, h) == (error, count, named, packed) {
        Ok(())
    } else {
        Err(format!(
            "strict {err:?}/{error:?}, nodes {n}/{count}, names {name}/{named}, packing {h}/{packed}"
        ))
    }
}

/// Compare the current source, not a saved digest that goes stale on edits.
#[test]
#[ignore = "requires Node and the pinned offline npm archives"]
fn real_rust_files_match_the_pinned_parser() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let paths: Vec<_> = include_str!("fixtures/rust_source_files.txt")
        .lines()
        .collect();
    let capture = std::process::Command::new("node")
        .current_dir(&root)
        .arg("crates/languages/tests/fixtures/rust_recovery_matrix.mjs")
        .arg(
            std::env::var_os("PINNED_ARCHIVES")
                .unwrap_or_else(|| "target/cm-reference/archives".into()),
        )
        .args(&paths)
        .output()
        .unwrap();
    assert!(
        capture.status.success(),
        "{}",
        String::from_utf8_lossy(&capture.stderr)
    );
    let rows = String::from_utf8(capture.stdout).unwrap();
    assert_eq!(rows.lines().count(), paths.len());
    for (path, row) in paths.into_iter().zip(rows.lines()) {
        let (id, error, count, named, packed): (String, Option<usize>, usize, u32, u32) =
            serde_json::from_str(row).unwrap();
        assert_eq!(id, path);
        let source = std::fs::read_to_string(root.join(path)).unwrap();
        replay(
            &source
                .replace("\r\n", "\n")
                .encode_utf16()
                .collect::<Vec<_>>(),
            error,
            count,
            named,
            packed,
        )
        .unwrap_or_else(|e| panic!("{path}: {e}"));
    }
}

#[test]
fn changed_rust_fragments_match_pinned_recovery_packing_and_strict_failures() {
    let mut errors = Vec::new();
    for (i, row) in include_str!("fixtures/rust_recovery_matrix.jsonl")
        .lines()
        .enumerate()
    {
        let (u, error, count, named, packed): (Vec<u16>, Option<usize>, usize, u32, u32) =
            serde_json::from_str(row).unwrap();
        if let Err(e) = replay(&u, error, count, named, packed) {
            errors.push(format!("{i}: {e} {:?}", String::from_utf16_lossy(&u)));
        }
    }
    assert!(
        errors.is_empty(),
        "{} differences:\n{}",
        errors.len(),
        errors.join("\n")
    );
}
