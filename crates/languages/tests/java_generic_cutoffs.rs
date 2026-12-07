use codemirror_languages::{
    language::{java::JavaTop, lezer::ParseError},
    language_data::java_language,
};

#[test]
fn deep_generic_cutoffs_match_the_pinned_ranges_and_packing() {
    let mut mismatches = Vec::new();
    for row in include_str!("fixtures/java_generic_cutoffs.jsonl").lines() {
        let (root, depth, spaced, stop, strict, error, count, hash): (
            String,
            usize,
            bool,
            usize,
            bool,
            Option<usize>,
            usize,
            u32,
        ) = serde_json::from_str(row).unwrap();
        let field = format!(
            "{}X{} field;",
            "A<".repeat(depth),
            if spaced { " >" } else { ">" }.repeat(depth)
        );
        let (top, doc) = if root == "Program" {
            (JavaTop::Program, format!("class C {{ {field} }}"))
        } else {
            (JavaTop::ClassContent, field)
        };
        let handle = java_language().configure(Some(top), Some(strict), None);
        let mut job = handle.parse_job_utf16(doc.encode_utf16().collect());
        let mut h = 2166136261u32;
        let mut n = 0;
        let e = match job.advance(stop, usize::MAX) {
            Ok(step) => {
                let out = step.output.unwrap();
                let mut stack = vec![out.tree.root()];
                while let Some(node) = stack.pop() {
                    n += 1;
                    for w in [
                        u32::from(node.term()),
                        node.range().start as u32,
                        node.range().end as u32,
                        u32::from(node.is_packed()),
                    ] {
                        h = (h ^ w).wrapping_mul(16777619);
                    }
                    stack.extend(node.children().rev());
                }
                None
            }
            Err(ParseError::UnexpectedToken { offset, .. }) => Some(offset),
            Err(e) => {
                mismatches.push(format!("{row}: {e:?}"));
                continue;
            }
        };
        if (e, n, h) != (error, count, hash) {
            mismatches.push(format!("{row}: {e:?} {n} {h}"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} differences:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
