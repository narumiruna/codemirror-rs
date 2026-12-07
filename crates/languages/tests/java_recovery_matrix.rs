use codemirror_languages::{
    language::{java::JavaTop, lezer::ParseError},
    language_data::java_language,
};

#[test]
fn recovering_names_ranges_packing_and_strict_offset_match_the_pin() {
    let mut mismatches = Vec::new();
    for row in include_str!("fixtures/java_recovery_matrix.jsonl").lines() {
        let (root, doc, error, count, named, hash): (
            String,
            Vec<u16>,
            Option<usize>,
            usize,
            u32,
            u32,
        ) = serde_json::from_str(row).unwrap();
        let top = if root == "Program" {
            JavaTop::Program
        } else {
            JavaTop::ClassContent
        };
        let parse = |strict| {
            java_language()
                .configure(Some(top), Some(strict), None)
                .parse_utf16(&doc)
        };
        let mut h = 2166136261u32;
        let mut names = h;
        let mut n = 0;
        let out = match parse(false) {
            Ok(tree) => tree,
            Err(e) => {
                mismatches.push(format!(
                    "{root} {:?}: {e:?}",
                    String::from_utf16_lossy(&doc)
                ));
                continue;
            }
        };
        let mut stack = vec![out.root()];
        while let Some(node) = stack.pop() {
            n += 1;
            for w in [
                u32::from(node.term()),
                node.range().start as u32,
                node.range().end as u32,
            ] {
                h = (h ^ w).wrapping_mul(16777619);
                names = (names ^ w).wrapping_mul(16777619);
            }
            h = (h ^ u32::from(node.is_packed())).wrapping_mul(16777619);
            stack.extend(node.children().rev());
        }
        let e = match parse(true) {
            Ok(_) => None,
            Err(ParseError::UnexpectedToken { offset, .. }) => Some(offset),
            Err(e) => panic!("{e:?}"),
        };
        if (n, names, h, e) != (count, named, hash, error) {
            mismatches.push(format!(
                "{root} {:?}: named={} packing={} strict={}",
                String::from_utf16_lossy(&doc),
                (n, names) == (count, named),
                h == hash,
                e == error
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} differences:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
