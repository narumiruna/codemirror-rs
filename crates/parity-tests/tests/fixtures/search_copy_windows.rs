//! Scale only the homogeneous prefix. The first greedy group takes the excess;
//! if the first group is lazy, the second takes it. No large reference exec.
pub struct Case {
    pub pattern: String,
    pub line: String,
    pub captures: Option<Vec<String>>,
}

impl Case {
    pub fn replaced(&self) -> String {
        let second = self.captures.as_ref().map_or_else(
            || self.line.clone(),
            |m| format!("<{}|{}|{}|{}>", m[1], m[2], m[8], m[9]),
        );
        format!("<undefined|undefined|undefined|undefined>\n{second}")
    }
}

pub fn cases() -> Vec<Case> {
    use serde_json::{Value, json};
    let mut cases = Vec::new();
    for row in include_str!("../../host-probes/x11/search/package-audit.txt")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .filter(|r| r[0] == "stock copy form")
    {
        let hits = row[3].as_array().unwrap();
        assert_eq!(
            hits[0],
            json!([
                0,
                2,
                ["OK", null, null, null, null, null, null, null, null, null]
            ])
        );
        assert_eq!(row[4], json!([0, 2]));
        let line = row[2].as_str().unwrap().to_owned();
        let captures = hits.get(1).map(|m| {
            assert_eq!(m[0], 3);
            assert_eq!(m[1], line.encode_utf16().count() + 3);
            serde_json::from_value(m[2].clone()).unwrap()
        });
        let c = Case {
            pattern: row[1].as_str().unwrap().to_owned(),
            line,
            captures,
        };
        assert_eq!(c.replaced(), row[5]);
        cases.push(c);
    }
    assert_eq!(cases.len(), 9);
    for (atom, n, lazy, folded) in [
        ("a", 8192, false, false),
        ("α", 8193, true, true),
        ("😀", 5000, false, false),
    ] {
        let first = format!("({atom}+{})", if lazy { "?" } else { "" });
        let rest = format!("({atom}+)").repeat(7);
        let copies = r"\1\2\3\4\5\6\7\8";
        let copies = if folded {
            format!("(?i:{copies})")
        } else {
            copies.to_owned()
        };
        // The Greek case runs on a flattened multiline window.
        let window = if folded { r"|never\nHERE" } else { "" };
        let pattern = format!(r"OK|^{first}{rest}(b|c)\9{copies}${window}");
        let prefix = atom.repeat(n);
        let copy = if folded {
            prefix.to_uppercase()
        } else {
            prefix.clone()
        };
        for (tail, success) in [
            ("bc".to_owned(), false),
            (format!("bb{copy}"), true),
            (format!("bc{copy}"), false),
        ] {
            let line = format!("{prefix}{tail}");
            let captures = success.then(|| {
                let mut groups = vec![atom.to_owned(); 10];
                groups[0] = line.clone();
                groups[1 + usize::from(lazy)] = atom.repeat(n - 7);
                groups[9] = "b".to_owned();
                groups
            });
            cases.push(Case {
                pattern: pattern.clone(),
                line,
                captures,
            });
        }
    }
    // The delimiter fixes the summed prefix width. The repeated first
    // capture must account for the suffix length beyond one full copy.
    let n = 8192;
    let pattern = format!(r"OK|^{}(b|c)\9\1\2\3\4\5\6\7\8\1$", "(a+)".repeat(8));
    for tail in [n - 1, n + 1, 2 * n - 7] {
        let line = format!("{}bb{}", "a".repeat(n), "a".repeat(tail));
        let captures = (tail > n).then(|| {
            let mut groups = vec![String::from("a"); 10];
            groups[0] = line.clone();
            groups[1] = "a".repeat(tail - n);
            groups[2] = "a".repeat(n - (tail - n) - 6);
            groups[9] = "b".to_owned();
            groups
        });
        cases.push(Case {
            pattern: pattern.clone(),
            line,
            captures,
        });
    }
    cases
}
